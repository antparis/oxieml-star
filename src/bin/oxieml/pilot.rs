use fs2::FileExt;
use num_complex::Complex64 as C;
use oxieml::{Observation, RoutePlan, parser::parse, quadruplay::QuadruplayPlan};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs::{self, File, OpenOptions};
use std::io::{BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error>>;
const SCHEMA: &str = "oxieml-pilot-1";
const MAX_ATTEMPTS: usize = 250_000;
const FILE_LIMIT: u64 = 128 * 1024;

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Config {
    leaves: Vec<[f64; 2]>,
    target: [f64; 2],
    tolerance: f64,
    max_arms: u8,
    max_cost: usize,
    max_attempts: usize,
    batch: usize,
}

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Status { Partial, Matched, Exhausted, BudgetReached }

#[derive(Clone, Serialize, Deserialize)]
struct Candidate {
    formula: String,
    value: [f64; 2],
    distance: f64,
    cost: usize,
    arms: u8,
}

#[derive(Serialize, Deserialize)]
struct State {
    schema: String,
    run_id: String,
    engine_fingerprint: String,
    platform: String,
    config: Config,
    lot: usize,
    checked: usize,
    refused: usize,
    total_candidates: usize,
    limit: usize,
    remaining_in_budget: usize,
    status: Status,
    last_phase: Option<String>,
    next_phase: Option<String>,
    decision: String,
    best: Option<Candidate>,
}

#[derive(Serialize, Deserialize)]
struct Sealed { sha256: String, data: State }

#[derive(Clone, Copy)]
enum Gate { E, Star, Quad }
impl Gate {
    fn name(self) -> &'static str { match self { Self::E=>"E",Self::Star=>"E*",Self::Quad=>"E3" } }
    fn arms(self) -> usize { if matches!(self, Self::Quad) {3} else {2} }
    fn cost(self) -> usize { match self { Self::E=>3,Self::Star=>4,Self::Quad=>7 } }
}
#[derive(Clone, Copy)]
struct Shape { root: Option<Gate>, inner: Option<(Gate,usize)> }

impl Shape {
    fn cost(self) -> usize { self.root.map_or(0, Gate::cost) + self.inner.map_or(0, |(g,_)|g.cost()) }
    fn leaves(self) -> usize { self.root.map_or(1, Gate::arms) + self.inner.map_or(0, |(g,_)|g.arms()-1) }
    fn phase(self) -> String {
        match (self.root,self.inner) {
            (None,_)=>"leaf".into(),
            (Some(g),None)=>format!("{} / cost {}",g.name(),self.cost()),
            (Some(g),Some((h,k)))=>format!("{} with {} in arm {} / cost {}",g.name(),h.name(),k+1,self.cost()),
        }
    }
}

struct Search { shapes: Vec<(usize,Shape)>, total: usize, eml: RoutePlan, star: RoutePlan }
impl Search {
    fn new(cfg: &Config) -> Result<Self> {
        if cfg.leaves.is_empty() || cfg.leaves.len()>8 || cfg.leaves.iter().flatten()
            .chain(cfg.target.iter()).any(|x|!x.is_finite() || x.abs()>1e100)
            || !cfg.tolerance.is_finite() || cfg.tolerance<0.0 || cfg.tolerance>1e100
            || !(2..=3).contains(&cfg.max_arms) || cfg.max_cost>11
            || !(1..=MAX_ATTEMPTS).contains(&cfg.max_attempts) || !(1..=4096).contains(&cfg.batch)
            || cfg.max_attempts.div_ceil(cfg.batch)>4096 {
            return Err("invalid pilot config: 1–8 finite leaves, 2–3 arms, cost ≤11, at most 4096 lots".into());
        }
        let gates: Vec<_>=[Gate::E,Gate::Star,Gate::Quad].into_iter()
            .filter(|g| g.arms()<=cfg.max_arms as usize).collect();
        let mut shapes=vec![Shape{root:None,inner:None}];
        for &g in &gates {
            shapes.push(Shape{root:Some(g),inner:None});
            for &h in &gates { for slot in 0..g.arms() {
                shapes.push(Shape{root:Some(g),inner:Some((h,slot))});
            }}
        }
        shapes.retain(|s|s.cost()<=cfg.max_cost);
        shapes.sort_by_key(|s|s.cost());
        let mut offset=0;
        let shapes:Vec<_>=shapes.into_iter().map(|s|{
            let start=offset; offset+=cfg.leaves.len().pow(s.leaves() as u32); (start,s)
        }).collect();
        if cfg.max_attempts.div_ceil(cfg.batch) + shapes.len() > 4096 {
            return Err("pilot lot limit exceeded when counting phase boundaries".into());
        }
        let strict=|s| -> Result<RoutePlan> {
            RoutePlan::from_tree_mixed_strict(&parse(s)?,Observation::Full)
                .map_err(|e|format!("{e:?}").into())
        };
        Ok(Self{shapes,total:offset,eml:strict("E(x0,x1)")?,star:strict("E*(x0,x1)")?})
    }
    fn at(&self,i:usize)->(usize,Shape) { self.shapes[self.shapes.partition_point(|(start,_)|*start<=i)-1] }
    fn apply(&self,g:Gate,args:&[C])->Option<C>{
        match g {
            Gate::E=>self.eml.evaluate_reference(args).ok(),
            Gate::Star=>self.star.evaluate_reference(args).ok(),
            Gate::Quad=>QuadruplayPlan::new(args[0],args[1],None).ok()?.evaluate(args[2]).ok(),
        }
    }
    fn eval(&self,cfg:&Config,i:usize)->Option<(C,String,usize,u8)>{
        let (start,s)=self.at(i);
        let mut n=i-start;
        let mut v=Vec::new();
        let mut names=Vec::new();
        for _ in 0..s.leaves(){
            let j=n%cfg.leaves.len(); n/=cfg.leaves.len();
            v.push(complex(cfg.leaves[j])); names.push(format!("L{j}"));
        }
        let mut arms=1;
        if let Some((g,slot))=s.inner{
            let end=slot+g.arms();
            let u=self.apply(g,&v[slot..end])?;
            let label=format!("{}({})",g.name(),names[slot..end].join(","));
            v.splice(slot..end,[u]); names.splice(slot..end,[label]); arms=g.arms();
        }
        if let Some(g)=s.root{
            let z=self.apply(g,&v)?;
            Some((z,format!("{}({})",g.name(),names.join(",")),s.cost(),g.arms().max(arms) as u8))
        }else{Some((v[0],names.remove(0),0,1))}
    }
}

fn complex(a:[f64;2])->C { C::new(a[0],a[1]) }
fn parse_complex(s:&str)->Result<[f64;2]>{
    let (a,b)=s.split_once(',').unwrap_or((s,"0"));
    Ok([a.parse()?,b.parse()?])
}
fn engine_fingerprint()->String{
    let mut sha=Sha256::new();
    for file in [include_bytes!("pilot.rs").as_slice(),include_bytes!("../../route.rs").as_slice(),
        include_bytes!("../../quadruplay.rs").as_slice(),include_bytes!("../../tree.rs").as_slice(),
        include_bytes!("../../../Cargo.toml").as_slice()] {
        sha.update((file.len() as u64).to_le_bytes());
        sha.update(file);
    }
    format!("{:x}",sha.finalize())
}
fn platform()->String{format!("{}-{}",std::env::consts::ARCH,std::env::consts::OS)}
fn hash(data:&State)->Result<String>{Ok(format!("{:x}",Sha256::digest(serde_json::to_vec(data)?)))}

fn latest(dir:&Path)->Result<Option<State>>{
    let mut newest=None;
    for item in fs::read_dir(dir)? {
        let p=item?.path();
        if let Some(n)=p.file_name().and_then(|x|x.to_str())
            .and_then(|n|n.strip_prefix("lot-")).and_then(|n|n.strip_suffix(".json"))
            .filter(|s|s.len()==6 && s.bytes().all(|b|b.is_ascii_digit()))
            .and_then(|s|s.parse::<usize>().ok()) {
            if newest.as_ref().is_none_or(|(i,_)|n>*i){newest=Some((n,p));}
        }
    }
    let Some((i,p))=newest else {return Ok(None)};
    if fs::metadata(&p)?.len()>FILE_LIMIT {return Err("checkpoint too large".into())}
    let s:Sealed=serde_json::from_reader(File::open(p)?)?;
    if s.data.schema!=SCHEMA || s.data.lot!=i || s.sha256!=hash(&s.data)? {
        return Err("checkpoint integrity, version or sequence mismatch".into());
    }
    Ok(Some(s.data))
}
fn lock(dir:&Path)->Result<File>{
    fs::create_dir_all(dir)?;
    let f=OpenOptions::new().create(true).truncate(false).read(true).write(true)
        .open(dir.join(".pilot-writer"))?;
    FileExt::try_lock_exclusive(&f).map_err(|e|format!("pilot directory is locked: {e}"))?;
    Ok(f)
}
fn save(dir:&Path,data:&State)->Result<()> {
    let dst=dir.join(format!("lot-{:06}.json",data.lot));
    let sha256=hash(data)?;
    let nonce=SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos();
    let tmp=dir.join(format!(".pilot-{}-{nonce}.tmp",std::process::id()));
    if dst.exists(){return Err("attempt to overwrite a committed lot".into());}
    let f=OpenOptions::new().create_new(true).write(true).open(&tmp)?;
    let mut w=BufWriter::new(f);
    #[derive(Serialize)] struct Borrowed<'a>{sha256:&'a str,data:&'a State}
    serde_json::to_writer_pretty(&mut w,&Borrowed{sha256:&sha256,data})?;
    w.write_all(b"\n")?;
    w.flush()?;
    w.get_ref().sync_all()?;
    drop(w);
    fs::rename(&tmp,&dst)?;
    #[cfg(unix)]
    File::open(dir)?.sync_all()?;
    Ok(())
}
fn view(s:&State){
    let filled=if s.limit==0{0}else{(20*s.checked/s.limit).min(20)};
    let bar=format!("{}{}","#".repeat(filled),"-".repeat(20-filled));
    let status=match s.status {Status::Partial=>"partial",Status::Matched=>"matched",Status::Exhausted=>"exhausted",Status::BudgetReached=>"budget_reached"};
    println!("[{bar}] {}/{} checked, {} refused, {} remaining, {status}. Next: {}.",
        s.checked,s.limit,s.refused,s.remaining_in_budget,s.next_phase.as_deref().unwrap_or("none"));
    if let Some(b)=&s.best{println!("Best checked: {} = {:?}, distance {:.4e}, cost {}, arms {}.",b.formula,b.value,b.distance,b.cost,b.arms);}
}
fn validate(s:&State,q:&Search)->Result<()>{
    if s.engine_fingerprint!=engine_fingerprint() || s.platform!=platform() {
        return Err("checkpoint was made with a different engine or platform; use the matching build to resume".into());
    }
    if s.total_candidates!=q.total || s.limit!=q.total.min(s.config.max_attempts) || s.checked>s.limit
        || s.refused>s.checked || s.remaining_in_budget!=s.limit-s.checked || s.lot>4096
        || (s.status==Status::Partial && s.checked>=s.limit)
        || (s.status==Status::Matched && !s.best.as_ref().is_some_and(|x|x.distance<=s.config.tolerance))
        || (s.status==Status::Exhausted && s.checked!=q.total)
        || (s.status==Status::BudgetReached && (s.checked!=s.limit||s.limit>=q.total)) {
        return Err("inconsistent checkpoint".into());
    }
    Ok(())
}
fn writer_active(dir:&Path)->Option<bool>{
    let f=File::open(dir.join(".pilot-writer")).ok()?;
    match FileExt::try_lock_shared(&f){
        Ok(())=>Some(false),
        Err(e) if e.kind()==std::io::ErrorKind::WouldBlock
            || e.raw_os_error().is_some_and(|code|Some(code)==fs2::lock_contended_error().raw_os_error())=>Some(true),
        Err(_)=>None,
    }
}
pub fn run(args:&[String])->Result<()> {
    let [mode,dir,opts @ ..]=args else {
        return Err("usage: oxieml --pilot|--pilot-resume|--pilot-status <dir> [options]".into());
    };
    let dir=PathBuf::from(dir);
    if mode=="--pilot-status" {
        let s=latest(&dir)?.ok_or("no saved lot")?;
        let active=writer_active(&dir);
        match opts {
            [] => {
                #[derive(Serialize)] struct Readout<'a>{#[serde(flatten)] state:&'a State,writer_active:Option<bool>}
                println!("{}",serde_json::to_string_pretty(&Readout{state:&s,writer_active:active})?);
            }
            [flag] if flag=="--pretty" => {
                view(&s);
                if s.status==Status::Partial {
                    println!("{}",match active{
                        Some(true)=>"Writer active.",
                        Some(false)=>"No active writer: stopped or interrupted, last lot is preserved.",
                        None=>"Writer state unknown on this storage.",
                    });
                }
            }
            _ => return Err("--pilot-status takes a directory and optional --pretty".into()),
        }
        return Ok(());
    }
    let start=mode=="--pilot";
    let mut cfg=Config{leaves:vec![[0.,0.],[1.,0.],[-1.,0.],[0.,1.],[0.,-1.],[2.,0.],[3.,2.],[3.,-2.]],
        target:[0.,0.],tolerance:1e-10,max_arms:3,max_cost:10,max_attempts:16_384,batch:64};
    let mut target=false;
    let mut custom_leaves=false;
    let mut replica=None;
    let mut pairs=opts.chunks_exact(2);
    for pair in &mut pairs {
        let [k,v]=pair else{unreachable!()};
        match k.as_str(){
            "--replica"=>replica=Some(PathBuf::from(v)),
            "--target" if start=>{cfg.target=parse_complex(v)?;target=true;},
            "--leaf" if start=>{if !custom_leaves{cfg.leaves.clear();custom_leaves=true;}cfg.leaves.push(parse_complex(v)?);},
            "--tol" if start=>cfg.tolerance=v.parse()?,
            "--max-arms" if start=>cfg.max_arms=v.parse()?,
            "--max-cost" if start=>cfg.max_cost=v.parse()?,
            "--max-attempts" if start=>cfg.max_attempts=v.parse()?,
            "--batch" if start=>cfg.batch=v.parse()?,
            _=>return Err(format!("invalid option for {mode}: {k}").into()),
        }
    }
    if !pairs.remainder().is_empty(){return Err("pilot options require values".into());}
    if start&&!target{return Err("--pilot requires --target re,im".into());}
    let _local_lock=lock(&dir)?;
    let _remote_lock=if let Some(p)=&replica {
        fs::create_dir_all(p)?;
        if p.canonicalize()?==dir.canonicalize()?{return Err("replica must be a different directory".into());}
        Some(lock(p)?)
    }else{None};
    let (mut s,q)=match (start,latest(&dir)?) {
        (true,None)=>{
            let q=Search::new(&cfg)?;
            let limit=q.total.min(cfg.max_attempts);
            let run_id=format!("{:x}-{:x}",SystemTime::now().duration_since(UNIX_EPOCH)?.as_nanos(),std::process::id());
            let s=State{schema:SCHEMA.into(),run_id,engine_fingerprint:engine_fingerprint(),platform:platform(),config:cfg,lot:0,checked:0,refused:0,total_candidates:q.total,
                limit,remaining_in_budget:limit,status:Status::Partial,last_phase:None,next_phase:Some(q.at(0).1.phase()),
                decision:"start at the lowest permitted modeled cost".into(),best:None};
            if replica.as_ref().map(|p|latest(p)).transpose()?.flatten().is_some(){
                return Err("replica already contains a run".into());
            }
            save(&dir,&s)?;
            (s,q)
        }
        (false,Some(s))=>{let q=Search::new(&s.config)?;validate(&s,&q)?;(s,q)}
        (true,Some(_))=>return Err("run already exists; use --pilot-resume".into()),
        (false,None)=>return Err("no saved lot to resume".into()),
    };
    if let Some(p)=&replica{
        match latest(p)? {
            Some(m) if m.run_id!=s.run_id || m.lot>s.lot=>return Err("replica has a different or newer run".into()),
            Some(m) if m.lot==s.lot=>{if hash(&m)?!=hash(&s)?{return Err("replica disagrees with local checkpoint".into());}},
            _=>save(p,&s)?,
        }
    }
    view(&s);
    while s.status==Status::Partial{
        let old_phase=s.next_phase.clone();
        let (start,shape)=q.at(s.checked);
        let phase_end=start+s.config.leaves.len().pow(shape.leaves() as u32);
        let end=(s.checked+s.config.batch).min(s.limit).min(phase_end);
        let t=complex(s.config.target);
        let mut last=s.checked;
        while s.checked<end {
            last=s.checked; s.checked+=1;
            if let Some((v,formula,cost,arms))=q.eval(&s.config,last){
                let distance=(v-t).norm();
                if distance.is_finite() && s.best.as_ref().is_none_or(|b|distance<b.distance){
                    s.best=Some(Candidate{formula,value:[v.re,v.im],distance,cost,arms});
                }
                if distance<=s.config.tolerance{s.status=Status::Matched;break;}
            }else{s.refused+=1;}
        }
        if s.status==Status::Partial && s.checked==s.limit{
            s.status=if s.checked==q.total{Status::Exhausted}else{Status::BudgetReached};
        }
        s.lot+=1;
        s.remaining_in_budget=s.limit-s.checked;
        s.last_phase=Some(q.at(last).1.phase());
        s.next_phase=(s.status==Status::Partial).then(||q.at(s.checked).1.phase());
        s.decision=match s.status{
            Status::Matched=>"verified numerical match in this catalog; stop without widening",
            Status::Exhausted=>"finite catalog exhausted; no match at stated tolerance",
            Status::BudgetReached=>"configured attempt cap reached; unvisited candidates remain",
            Status::Partial if old_phase!=s.next_phase=>"no match yet; advance to next permitted phase",
            Status::Partial=>"no match yet; continue current phase",
        }.into();
        save(&dir,&s)?;
        if let Some(p)=&replica{save(p,&s)?;}
        view(&s);
    }
    Ok(())
}

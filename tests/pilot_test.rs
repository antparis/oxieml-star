#![cfg(feature = "pilot")]

use serde_json::Value;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

struct Scratch(PathBuf);
impl Scratch {
    fn new() -> Self {
        let n=SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let p=std::env::temp_dir().join(format!("oxieml-pilot-test-{}-{n}",std::process::id()));
        fs::create_dir(&p).unwrap(); Self(p)
    }
}
impl Drop for Scratch { fn drop(&mut self){let _=fs::remove_dir_all(&self.0);} }
fn cmd()->Command { Command::new(env!("CARGO_BIN_EXE_oxieml")) }
fn run(c:&mut Command)->Output{
    let o=c.output().unwrap();
    assert!(o.status.success(),"{:?}: {}",c,String::from_utf8_lossy(&o.stderr));
    o
}
fn status(p:&Path)->Value{
    let o=run(cmd().arg("--pilot-status").arg(p));
    serde_json::from_slice(&o.stdout).unwrap()
}

#[test]
fn abrupt_kill_and_replica_resume_match_uninterrupted_run(){
    let s=Scratch::new();
    let local=s.0.join("interrupted");
    let replica=s.0.join("replica");
    let uninterrupted=s.0.join("uninterrupted");
    let flags=["--target","900,900","--batch","1","--max-attempts","800"];
    let mut child=cmd().arg("--pilot").arg(&local).args(flags).arg("--replica").arg(&replica)
        .stdout(Stdio::null()).stderr(Stdio::piped()).spawn().unwrap();
    let deadline=Instant::now()+Duration::from_secs(8);
    while !replica.join("lot-000003.json").exists(){
        match child.try_wait().unwrap(){
            Some(_)=>panic!("pilot exited before checkpoint: {}",String::from_utf8_lossy(&child.wait_with_output().unwrap().stderr)),
            None if Instant::now()>=deadline=>{let _=child.kill();let _=child.wait();panic!("no replica checkpoint");},
            None=>std::thread::sleep(Duration::from_millis(2)),
        }
    }
    assert_eq!(status(&replica)["writer_active"],true);
    child.kill().unwrap();
    assert!(!child.wait().unwrap().success());
    let saved=status(&replica);
    let cursor=saved["checked"].as_u64().unwrap();
    assert!(cursor>=3 && cursor<800);
    assert_eq!(saved["status"],"partial");
    assert_eq!(saved["writer_active"],false);
    assert_eq!(saved["remaining_in_budget"],800-cursor);

    // Resume using only the replica, without access to the first directory.
    fs::rename(&local,s.0.join("unavailable")).unwrap();
    run(cmd().arg("--pilot-resume").arg(&replica));
    run(cmd().arg("--pilot").arg(&uninterrupted).args(flags));
    let resumed=status(&replica);
    let continuous=status(&uninterrupted);
    for k in ["checked","refused","status","decision","best","remaining_in_budget","lot"]{
        assert_eq!(resumed[k],continuous[k],"different final {k}");
    }
    assert_eq!(resumed["status"],"budget_reached");
    assert_eq!(resumed["checked"],800);
}

#[test]
fn early_match_decreases_work_and_third_arm_is_used_when_needed(){
    let s=Scratch::new();
    let leaf=s.0.join("leaf");
    run(cmd().arg("--pilot").arg(&leaf).args(["--target","1,0"]));
    let a=status(&leaf);
    assert_eq!(a["status"],"matched");
    assert_eq!(a["best"]["arms"],1);
    assert!(a["remaining_in_budget"].as_u64().unwrap()>0);
    let arm=s.0.join("third");
    run(cmd().arg("--pilot").arg(&arm).args(["--target","-5,0","--max-cost","7",
        "--leaf","0","--leaf","1","--leaf","3,2","--leaf","3,-2"]));
    let found=status(&arm);
    assert_eq!(found["status"],"matched");
    assert_eq!(found["best"]["arms"],3);
    assert_eq!(found["best"]["cost"],7);
}

#[test]
fn corrupt_checkpoint_is_not_used(){
    let s=Scratch::new();
    run(cmd().arg("--pilot").arg(&s.0).args(["--target","1,0"]));
    let newest=fs::read_dir(&s.0).unwrap().filter_map(|x|x.ok()).map(|x|x.path())
        .filter(|p|p.extension().and_then(|x|x.to_str())==Some("json")).max().unwrap();
    let mut v:Value=serde_json::from_slice(&fs::read(&newest).unwrap()).unwrap();
    v["data"]["checked"]=99.into();
    fs::write(&newest,serde_json::to_vec(&v).unwrap()).unwrap();
    let o=cmd().arg("--pilot-resume").arg(&s.0).output().unwrap();
    assert!(!o.status.success());
    assert!(String::from_utf8_lossy(&o.stderr).contains("integrity"));
}

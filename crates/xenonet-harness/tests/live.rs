//! One small call to a real program, on this machine's own sign-in, so by hand alone:
//!
//!   npm run cargo -- test -p xenonet-harness --test live -- --ignored --nocapture

use serde_json::json;
use std::path::PathBuf;
use std::sync::atomic::AtomicBool;
use std::time::Duration;
use xenonet_harness::{of_model, Call, Place};

#[test]
#[ignore = "calls a real model, which the person's account pays for"]
fn a_real_call_answers() {
    let model = std::env::var("HARNESS_MODEL").unwrap_or_else(|_| "claude-haiku-4-5".into());
    let program = of_model(&model).expect("a model one of the programs runs");
    let place = Place { home: std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default(), ..Place::default() };
    let path = program.find(&place).expect("the program is installed");
    assert!(program.signed_in(&place, &path), "{} is signed in", program.name());
    let schema = json!({ "type": "object", "additionalProperties": false, "required": ["sum"], "properties": { "sum": { "type": "integer" } } });
    let run_dir = std::env::temp_dir().join(format!("xenonet-harness-live-{}", std::process::id()));
    let abort = AtomicBool::new(false);
    let call = Call {
        model: &model,
        effort: "low",
        prompt: "What is 19 + 23?",
        schema: &schema,
        schema_name: "sum",
        run_dir: &run_dir,
        server: None,
        timeout: Duration::from_secs(120),
        abort: &abort,
    };
    let answer = program.run(&place, &path, &call, &mut |e| eprintln!("{e:?}"));
    let _ = std::fs::remove_dir_all(&run_dir);
    let answer = answer.expect("an answer");
    eprintln!("{answer:?}");
    assert_eq!(answer.output["sum"], 42);
}

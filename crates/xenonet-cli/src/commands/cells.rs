//! xenonet cells: the cell every Claude Code run in a cell begins from
//! (docs/design/confinement.md, "A run in a cell"). `prepare` makes it, in
//! this process (it takes minutes, which isn't a request's), behind your
//! wall, which the local service tells you: and it's yours, since that
//! answer is refused from under an agent. It signs in to nothing.

use crate::args::Flags;
use crate::js::{on, t};
use crate::out::{c, json, print, Done, Fail};
use crate::reach::need;
use serde_json::Value;

pub const HELP: &str = include_str!("help/cells.txt");

fn wall(flags: &Flags) -> Result<Value, Fail> {
    need(flags)?.request("GET", "/api/cells", None, &[]).map_err(|r| Fail::new(r.message, 1))
}

fn show(v: &Value) {
    if !on(v, "supported") {
        print("Cells aren't available here: Adytum makes them with Lima, which runs on macOS and Linux.");
    } else if let Some(p) = v.get("prepared").filter(|p| !p.is_null()) {
        print(format!("{} The cell {} is prepared behind your wall, with {}.", c::green("✓"), t(p, "cell"), t(p, "version")));
    } else {
        print("No cell is prepared behind your wall yet. xenonet cells prepare makes one.");
    }
}

pub fn run(args: &[String], flags: &Flags) -> Done {
    match args.first().map_or("status", String::as_str) {
        "status" => {
            let v = wall(flags)?;
            if flags.on("json") {
                json(&v);
            } else {
                show(&v);
            }
            Ok(0)
        }
        "prepare" => {
            // Asked of the service first, which refuses it from under an agent.
            let v = wall(flags)?;
            if !on(&v, "supported") {
                return Err(Fail::new("cells aren't available here: Adytum makes them with Lima, which runs on macOS and Linux", 1));
            }
            if !flags.on("json") {
                print("Preparing the cell behind your wall: a new VM, its packages, and Claude Code. This takes a few minutes, and signs in to nothing.");
            }
            let made = xenonet_service::cells::prepare_for(&t(&v, "wall")).map_err(|why| Fail::new(why, 1))?;
            let v = serde_json::json!({ "wall": t(&v, "wall"), "supported": true, "prepared": made });
            if flags.on("json") {
                json(&v);
            } else {
                show(&v);
            }
            Ok(0)
        }
        sub => Err(Fail::new(format!("no such: xenonet cells {sub}. xenonet cells --help says more."), 2)),
    }
}

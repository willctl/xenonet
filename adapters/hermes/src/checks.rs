//! Hermes Agent's doctor check: whether XenoNet's plugin for Hermes is
//! installed, turned on, has its token, and has been heard from lately.

use crate::plugin as hp;
use async_trait::async_trait;
use xenonet_adapter::check::Facts;
use xenonet_adapter::{Check, CheckCtx, CheckRow, Slot, Stop, Verdict};
use xenonet_text::text::display;
use xenonet_text::units::duration;

/// The checks, in the order they show.
pub fn all() -> Vec<Box<dyn Check>> {
    vec![Box::new(Plugin)]
}

struct Plugin;

#[async_trait(?Send)]
impl Check for Plugin {
    fn row(&self) -> CheckRow {
        CheckRow { id: "actors.hermes-plugin", group: "Actors", title: "XenoNet's plugin for Hermes reports", slot: Slot::Actors }
    }

    /// It reads files, not XenoNet, so it answers with actors off too.
    async fn run(&self, c: &dyn CheckCtx) -> Result<Verdict, Stop> {
        let f = Facts(c.facts());
        let (home, given) = (f.home(), f.get("hermesHome").map(display));
        if !c.exists(&hp::root(&home, given.as_deref()).display().to_string()).await? {
            return Ok(Verdict::ok("Hermes Agent isn't on this computer, so its plugin has nothing to do"));
        }
        let now = c.now().await?;
        let st = hp::inspect(&home, given.as_deref(), now);
        let shown = |p: &std::path::Path| xenonet_os::paths::tilde(&p.display().to_string(), &home);
        if !st.installed {
            return Ok(Verdict::info("XenoNet's plugin for Hermes isn't installed, so Hermes is only observed", Some("xenonet connect hermes adds it. It's optional.")));
        }
        if !st.current {
            return Ok(Verdict::warn("the plugin in Hermes's plugins folder isn't the one this XenoNet ships", Some("xenonet connect hermes updates it.")));
        }
        if st.token == "loose" {
            return Ok(Verdict::warn("the plugin's token file can be read by other users, so the plugin ignores it", Some(&format!("chmod 600 {}", shown(&st.dir.join("token"))))));
        }
        if st.token != "ok" || !st.enabled {
            let todo = hp::owner_steps(&st, &shown);
            let lacks: Vec<&str> = [(st.token != "ok").then_some("has no token"), (!st.enabled).then_some("isn't turned on")].into_iter().flatten().collect();
            return Ok(Verdict::info(format!("the plugin is installed but {}", lacks.join(" and ")), Some(&todo.join(" "))));
        }
        Ok(match st.reported {
            None => Verdict::info("the plugin is installed, turned on and has its token, but hasn't reported yet", Some("It starts with Hermes's next session.")),
            Some((false, _)) => Verdict::warn(
                "the plugin can't reach XenoNet or isn't accepted: its last heartbeat failed",
                Some("Check the token in XenoNet's Actors panel (New token), and that XenoNet is running."),
            ),
            Some((true, age)) if age > hp::STALE_MS => Verdict::info(format!("the plugin last reported {} ago, so no Hermes process is running it now", duration(Some(age))), None),
            Some((true, _)) if st.held > 0 && !st.injection => Verdict::warn(
                format!(
                    "Hermes doesn't let the plugin hand it messages, so {} from other agents {}",
                    if st.held == 1 { "one".into() } else { st.held.to_string() },
                    if st.held == 1 { "waits" } else { "wait" }
                ),
                Some(&format!("Allow it, if you want Hermes to read them: {}", hp::ALLOW_INJECTION)),
            ),
            Some((true, age)) if !st.injection => Verdict::info(
                format!("the plugin is installed, turned on and reporting (last heartbeat {} ago); other agents' messages can't reach Hermes's sessions yet", duration(Some(age))),
                Some(&format!("Allow them, if you want: {}", hp::ALLOW_INJECTION)),
            ),
            Some((true, age)) => Verdict::ok(format!("the plugin is installed, turned on and reporting (last heartbeat {} ago)", duration(Some(age)))),
        })
    }
}

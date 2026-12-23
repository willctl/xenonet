//! What the doctor asks of the crates it doesn't know: the store, the
//! machine's keys, the process lookups and git, which the service's doctor
//! and the one `xenonet doctor` runs with no XenoNet answering are given
//! alike; and, in the service, the networks across machines.

use serde_json::Value;
use std::path::Path;
use std::sync::Arc;
use xenonet_doctor::machine::{Asks, Network, NetworkRow};
use xenonet_net::doctor as net;
use xenonet_net::files::Dir;

/// The answers for an instance, by its name (None for the installed one)
/// and whether it's the demo.
pub fn asks(instance: Option<&str>, demo: bool) -> Asks {
    Asks {
        standing: store_standing,
        machine_key: super::keys::machine_standing(instance, demo),
        procs: super::runtime::procs::self_test,
        git_needs_tools: xenonet_sources::git::needs_dev_tools,
    }
}

/// Why the store in a state folder can't be used, if it can't: data from
/// an earlier build, or another version's store, which the machine is set
/// up again for.
fn store_standing(state_dir: &str) -> Option<String> {
    match xenonet_store::standing(Path::new(state_dir)) {
        xenonet_store::Standing::SetUpAgain(why) => Some(why),
        xenonet_store::Standing::None | xenonet_store::Standing::Ready => None,
    }
}

/// The networks, as this machine keeps them in its state folder and the
/// store.
pub fn network(state_dir: &str, kept: Arc<dyn xenonet_net::persist::Persist>) -> Arc<dyn Network> {
    Arc::new(Kept(Dir::new(Path::new(state_dir).join("network"), kept)))
}

struct Kept(Dir);

impl Network for Kept {
    fn standing(&self) -> Value {
        net::standing(&self.0)
    }

    fn rows(&self) -> Vec<NetworkRow> {
        // The network as this machine keeps it, then how it asks the person
        // and keeps their root key, once an identity was set up here.
        let ready = net::checks(&self.0, xenonet_text::time::now_ms()).into_iter().chain(net::identity_checks(&self.0));
        // Each relay this machine has, asked as its endpoint would reach it.
        let relays = net::relays(&self.0).into_iter().map(|p| NetworkRow { id: p.id(), title: p.title(), verdict: Box::pin(p.check()) });
        ready.map(|(id, title, verdict)| NetworkRow::ready(id, title, verdict)).chain(relays).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use xenonet_net::persist::Persist as _;

    // What the store keeps reaches the doctor as rows: here a machine in no
    // network with a relay of its own, which nothing answers at.
    #[tokio::test(flavor = "multi_thread")]
    async fn the_networks_rows_come_from_what_the_store_keeps() {
        let dir = std::env::temp_dir().join(format!("xenonet-compose-doctor-{}", std::process::id()));
        let kept = Arc::new(crate::compose::net::StorePersist(Arc::new(xenonet_store::Db::memory().unwrap())));
        let net = network(&dir.to_string_lossy(), kept.clone());
        assert_eq!(net.standing(), Value::Null);
        assert!(net.rows().is_empty());
        kept.put_own_relays(&["https://127.0.0.1:1".into()]).unwrap();
        let mut rows = net.rows();
        assert_eq!(rows.iter().map(|r| r.id.as_str()).collect::<Vec<_>>(), ["network.relay.127.0.0.1:1"]);
        assert_eq!(rows.remove(0).verdict.await["status"], "warn");
    }
}

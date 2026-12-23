//! What the doctor asks of the crates it doesn't know: the store, the
//! machine's keys and the process lookups. The service's doctor and the
//! one `xenonet doctor` runs with no XenoNet answering are given the same.

use std::path::Path;
use xenonet_doctor::machine::Asks;

/// The answers for an instance, by its name (None for the installed one)
/// and whether it's the demo.
pub fn asks(instance: Option<&str>, demo: bool) -> Asks {
    Asks { standing: store_standing, machine_key: super::keys::machine_standing(instance, demo), procs: super::runtime::procs::self_test }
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

//! The console's system panel: what the computer running XenoNet is doing
//! (xenolib-os's system.rs reads it), and the demo's computer, made up.

use async_trait::async_trait;
use serde_json::Value;
use std::sync::Arc;
use xenolib_os::stats;
use xenolib_os::system::System;
use xenolib_text::time::now_ms;
use xenonet_api::cores::{SystemStats, R};

/// This computer, read while a window looks.
pub struct SystemPanel(pub Arc<System>);

#[async_trait]
impl SystemStats for SystemPanel {
    async fn read(&self) -> R<Value> {
        Ok(self.0.read().await)
    }

    fn stop(&self) {
        self.0.stop();
    }
}

/// The demo's computer: it breathes slowly, the same way each time the
/// clock comes round.
pub struct DemoSystem;

#[async_trait]
impl SystemStats for DemoSystem {
    async fn read(&self) -> R<Value> {
        Ok(stats::demo_reading(now_ms()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn the_live_panel_exposes_its_source_while_the_demo_supplies_synthetic_data() {
        let source = System::new();
        let p: Box<dyn SystemStats> = Box::new(SystemPanel(source.clone()));
        let reading = p.read().await.unwrap();
        assert_eq!(reading, source.read().await);
        p.stop();
        assert!(DemoSystem.read().await.unwrap()["cpu"]["cores"].as_array().unwrap().len() > 1);
    }
}

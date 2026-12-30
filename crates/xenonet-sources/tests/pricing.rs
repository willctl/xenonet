//! Provider contracts captured by the XenoNet probes must agree with the
//! public rates the app reads from the pinned model library.

use serde_json::Value;
use xenolib_model::usage::pricing::{price_of, Provider, PRICES_CHECKED};
use xenolib_text::time::parse_iso;

// The rates of a record's contract/prices.json, { model: { input, … } }.
fn contract(record: &str) -> Result<serde_json::Map<String, Value>, Box<dyn std::error::Error>> {
    let file = format!("{}/../../integrations/{record}/contract/prices.json", env!("CARGO_MANIFEST_DIR"));
    let text = std::fs::read_to_string(&file).map_err(|e| format!("{file}: {e}"))?;
    Ok(serde_json::from_str(&text).map_err(|e| format!("{file}: {e}"))?)
}

// Each provider's published rates, as its probe last read them: a price
// that moves there fails here until pricing.json has it.
#[test]
fn prices_are_what_the_providers_publish() -> Result<(), Box<dyn std::error::Error>> {
    let at = Some(parse_iso(&format!("{PRICES_CHECKED}T00:00:00Z")).unwrap());
    for (record, provider, fewest) in
        [("anthropic-api", Provider::Anthropic, 20), ("openai-api", Provider::OpenAi, 20), ("xai-api", Provider::Xai, 4), ("google-api", Provider::Google, 6)]
    {
        let published = contract(record)?;
        assert!(published.len() >= fewest, "{record} has {} models", published.len());
        for (model, rates) in &published {
            let p = price_of(model, at).unwrap_or_else(|| panic!("{model} has a price at {record} and none in pricing.json"));
            assert_eq!(p.provider, provider, "{model}");
            let long = p.long_context.as_ref().filter(|l| l.until.is_none());
            let cache = long.map(|l| l.scale_cache.unwrap_or(l.input / p.input));
            for (name, rate) in rates.as_object().unwrap() {
                let ours = match name.as_str() {
                    "input" => Some(p.input),
                    "output" => Some(p.output),
                    "read" => Some(p.read),
                    "write" | "write5m" => p.write5m,
                    "write1h" => p.write1h,
                    "fast_input" => p.fast.map(|f| f.input),
                    "fast_output" => p.fast.map(|f| f.output),
                    "priority_input" => p.priority.map(|x| x * p.input),
                    "priority_output" => p.priority.map(|x| x * p.output),
                    "priority_read" => p.priority.map(|x| x * p.read),
                    "long_over" => long.map(|l| l.over),
                    "long_input" => long.map(|l| l.input),
                    "long_output" => long.map(|l| l.output),
                    "long_read" => cache.map(|c| c * p.read),
                    "long_write" | "long_write5m" => p.write5m.zip(cache).map(|(w, c)| w * c),
                    "long_write1h" => p.write1h.zip(cache).map(|(w, c)| w * c),
                    n => panic!("{record} has a rate this test doesn't know: {n}"),
                };
                let rate = rate.as_f64().unwrap();
                assert!(ours.is_some_and(|o| (o - rate).abs() <= rate * 0.005), "{model}'s {name} is {rate} at {record} and {ours:?} in pricing.json");
            }
        }
    }
    Ok(())
}

// The models Codex offers, from its own list: each one a session can run
// has a price.
#[test]
fn every_model_codex_offers_has_a_price() {
    let file = format!("{}/../../integrations/openai-api/contract/codex-models.json", env!("CARGO_MANIFEST_DIR"));
    let models: Vec<String> = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    assert!(models.len() > 5);
    for m in models {
        assert!(price_of(&m, None).is_some(), "Codex offers {m}, which has no price");
    }
}

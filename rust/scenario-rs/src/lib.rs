//! JS bindings for `engine-scenario.ts`: generated from the signatures in `port.rs` by rust-anything.
//! Regenerate with `rust-anything refresh` after changing them.

use wasm_bindgen::prelude::*;

pub mod port;
pub mod utf16;

/// `runScenario`.
fn run_scenario_inner(scenario_json: String) -> Result<String, String> {
    let out = port::run_scenario(scenario_json)?;
    Ok(out)
}

#[wasm_bindgen(js_name = "runScenario")]
pub fn run_scenario(scenario_json: String) -> Result<String, JsError> {
    run_scenario_inner(scenario_json).map_err(|e| JsError::new(&e))
}

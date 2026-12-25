//! What a page sees of tex-ls: one class that takes and gives JSON.
use texls::browser::Browser;
use wasm_bindgen::prelude::wasm_bindgen;

#[wasm_bindgen]
#[derive(Default)]
pub struct LanguageSession(Browser);

#[wasm_bindgen]
impl LanguageSession {
    #[wasm_bindgen(constructor)]
    pub fn new() -> Self {
        Self::default()
    }

    /// Takes the parameters of one message and gives its result. Throws the
    /// text of the error if there is one.
    pub fn dispatch(&mut self, method: &str, params: &str) -> Result<String, String> {
        let params = serde_json::from_str(params).map_err(|error| error.to_string())?;
        self.0.dispatch(method, &params)
    }
}

//! The providers the api agent can use, kept in `providers.json` (`server/agents/api/providers.ts` and `parseProvider`
//! of `server/validate.ts`). Each call reads and writes the file, so the app and a turn's own process agree on it.

use crate::js;
use fstack_core::{
    AgentCatalog, CatalogModel, Locale, Param, Params, Provider, ProviderEffort, ProviderInput, ProviderModel,
    SavedProvider, load_providers, save_providers, translate,
};
use serde_json::{Map, Value};
use std::{fmt, io, path::Path};

/// What Settings sent is refused: the locale key and what fills its `{name}`s, as the server's 400 `HttpError`.
#[derive(Debug, PartialEq, Eq)]
pub struct InvalidProvider {
    pub key: &'static str,
    pub params: Params,
}

impl fmt::Display for InvalidProvider {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&translate(Locale::En, self.key, Some(&self.params)))
    }
}

impl std::error::Error for InvalidProvider {}

fn bad(key: &'static str, params: &[(&str, &str)]) -> InvalidProvider {
    let params = params.iter().map(|(k, v)| ((*k).to_owned(), Param::from(*v))).collect();
    InvalidProvider { key, params }
}

/// `str` of validate.ts: a string of at most `max` UTF-16 units.
fn text(v: Option<&Value>, field: &str, max: usize) -> Result<String, InvalidProvider> {
    match v {
        Some(Value::String(s)) if s.encode_utf16().count() <= max => Ok(s.clone()),
        _ => Err(bad("err.text", &[("field", field)])),
    }
}

fn trimmed(v: Option<&Value>, field: &str, max: usize) -> Result<String, InvalidProvider> {
    text(v, field, max).map(|s| js::trim(&s).to_owned())
}

/// `/^https?:\/\/\S+$/i` and `URL.canParse`.
fn is_http_url(s: &str) -> bool {
    let rest = ["http://", "https://"].iter().find_map(|p| {
        s.get(..p.len())
            .filter(|head| head.eq_ignore_ascii_case(p))
            .map(|_| &s[p.len()..])
    });
    rest.is_some_and(|r| !r.is_empty() && !r.chars().any(js::is_space)) && reqwest::Url::parse(s).is_ok()
}

fn is_effort_name(s: &str) -> bool {
    (1..=32).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-'))
}

fn list<'a>(v: Option<&'a Value>, max: usize, field: &str) -> Result<&'a Vec<Value>, InvalidProvider> {
    v.and_then(Value::as_array)
        .filter(|a| a.len() <= max)
        .ok_or_else(|| bad("err.list", &[("field", field)]))
}

fn parse_effort(e: &Value, field: &str) -> Result<ProviderEffort, InvalidProvider> {
    let name = trimmed(e.get("name"), &format!("{field}.name"), 32)?;
    if !is_effort_name(&name) {
        return Err(bad("err.effortName", &[("name", &name)]));
    }
    match e.get("params") {
        Some(Value::Object(params)) => Ok(ProviderEffort {
            name,
            params: params.clone(),
        }),
        _ => Err(bad("err.effortParams", &[("name", &name)])),
    }
}

fn parse_model(m: &Value, field: &str) -> Result<ProviderModel, InvalidProvider> {
    let id = trimmed(m.get("id"), &format!("{field}.id"), 200)?;
    if id.is_empty() || id.chars().any(js::is_space) {
        return Err(bad("err.modelId", &[("field", &format!("{field}.id"))]));
    }
    let efforts_field = format!("{field}.efforts");
    let mut efforts: Vec<ProviderEffort> = Vec::new();
    for (j, e) in list(m.get("efforts"), 20, &efforts_field)?.iter().enumerate() {
        efforts.push(parse_effort(e, &format!("{efforts_field}[{j}]"))?);
    }
    if let Some(dup) = efforts
        .iter()
        .enumerate()
        .find(|(j, e)| efforts[..*j].iter().any(|x| x.name == e.name))
    {
        return Err(bad("err.duplicate", &[("name", &dup.1.name)]));
    }
    let label = match m.get("label") {
        None | Some(Value::Null) => String::new(),
        label => trimmed(label, &format!("{field}.label"), 120)?,
    };
    Ok(ProviderModel { id, label, efforts })
}

/// A provider from Settings, checked as the server checks it. `apiKey` left out stays `None`, which keeps the saved key.
pub fn parse_provider(body: &Value) -> Result<ProviderInput, InvalidProvider> {
    let name = trimmed(body.get("name"), "name", 80)?;
    if name.is_empty() {
        return Err(bad("err.providerName", &[]));
    }
    let base_url = trimmed(body.get("baseUrl"), "baseUrl", 500)?;
    if !is_http_url(&base_url) {
        return Err(bad("err.baseUrl", &[]));
    }
    let api_key = body
        .get("apiKey")
        .map(|k| trimmed(Some(k), "apiKey", 4000))
        .transpose()?;
    let mut models: Vec<ProviderModel> = Vec::new();
    for (i, m) in list(body.get("models"), 200, "models")?.iter().enumerate() {
        models.push(parse_model(m, &format!("models[{i}]"))?);
    }
    if let Some(dup) = models
        .iter()
        .enumerate()
        .find(|(i, m)| models[..*i].iter().any(|x| x.id == m.id))
    {
        return Err(bad("err.duplicate", &[("name", &dup.1.id)]));
    }
    Ok(ProviderInput {
        name,
        base_url,
        api_key,
        models,
    })
}

fn shown(p: &SavedProvider) -> Provider {
    Provider {
        id: p.id.clone(),
        name: p.name.clone(),
        base_url: p.base_url.clone(),
        models: p.models.clone(),
        has_key: !p.api_key.is_empty(),
    }
}

/// The key never leaves this crate but in `resolve_api`.
pub fn list_providers(data: &Path) -> io::Result<Vec<Provider>> {
    Ok(load_providers(data)?.iter().map(shown).collect())
}

/// Made from the name, then fixed: workspaces name a provider's models "<id>/<model id>".
fn new_id(name: &str, taken: &[SavedProvider]) -> String {
    let mut base = String::new();
    let mut gap = false;
    for c in name.to_lowercase().chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if gap && !base.is_empty() {
                base.push('-');
            }
            gap = false;
            base.push(c);
        } else {
            gap = true;
        }
    }
    base.truncate(32);
    if base.is_empty() {
        base = "provider".into();
    }
    let mut id = base.clone();
    for n in 2.. {
        if !taken.iter().any(|p| p.id == id) {
            break;
        }
        id = format!("{base}-{n}");
    }
    id
}

pub fn add_provider(data: &Path, input: ProviderInput) -> io::Result<Provider> {
    let mut saved = load_providers(data)?;
    let p = SavedProvider {
        id: new_id(&input.name, &saved),
        name: input.name,
        base_url: input.base_url,
        api_key: input.api_key.unwrap_or_default(),
        models: input.models,
    };
    let out = shown(&p);
    saved.push(p);
    save_providers(data, &saved)?;
    Ok(out)
}

/// An `apiKey` of the input replaces the saved one, even "" (which removes it); none keeps it.
pub fn update_provider(data: &Path, id: &str, input: ProviderInput) -> io::Result<Option<Provider>> {
    let mut saved = load_providers(data)?;
    let Some(p) = saved.iter_mut().find(|p| p.id == id) else {
        return Ok(None);
    };
    p.name = input.name;
    p.base_url = input.base_url;
    p.models = input.models;
    if let Some(key) = input.api_key {
        p.api_key = key;
    }
    let out = shown(p);
    save_providers(data, &saved)?;
    Ok(Some(out))
}

pub fn delete_provider(data: &Path, id: &str) -> io::Result<bool> {
    let mut saved = load_providers(data)?;
    let before = saved.len();
    saved.retain(|p| p.id != id);
    if saved.len() == before {
        return Ok(false);
    }
    save_providers(data, &saved)?;
    Ok(true)
}

/// The api agent's models, named "<provider id>/<model id>", each with the efforts set up for it.
pub fn api_catalog(data: &Path) -> io::Result<AgentCatalog> {
    let models: Vec<CatalogModel> = load_providers(data)?
        .iter()
        .flat_map(|p| {
            p.models.iter().map(move |m| CatalogModel {
                id: format!("{}/{}", p.id, m.id),
                label: format!("{} · {}", p.name, if m.label.is_empty() { &m.id } else { &m.label }),
                efforts: Some(m.efforts.iter().map(|e| e.name.clone()).collect()),
            })
        })
        .collect();
    let mut efforts: Vec<String> = Vec::new();
    for e in models.iter().flat_map(|m| m.efforts.iter().flatten()) {
        if !efforts.contains(e) {
            efforts.push(e.clone());
        }
    }
    Ok(AgentCatalog { models, efforts })
}

/// Where one turn goes.
pub struct ApiTarget {
    /// "<provider id>/<model id>", as the catalog lists it.
    pub id: String,
    pub base_url: String,
    pub api_key: String,
    /// The id the provider knows the model by.
    pub model: String,
    pub params: Map<String, Value>,
}

// Written by hand so a log of a target never holds the key.
impl fmt::Debug for ApiTarget {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("ApiTarget")
            .field("id", &self.id)
            .field("base_url", &self.base_url)
            .field("has_key", &!self.api_key.is_empty())
            .finish_non_exhaustive()
    }
}

/// Where one turn of the api agent goes; an empty model is the first one set up. The error is why it cannot go.
pub fn resolve_api(data: &Path, model: &str, effort: &str) -> Result<ApiTarget, String> {
    let saved = load_providers(data).map_err(|e| e.to_string())?;
    // Provider ids hold no "/", so the first one splits them from a model id that may hold more ("openai/gpt-x").
    let found = if model.is_empty() {
        saved.iter().find(|p| !p.models.is_empty()).map(|p| (p, &p.models[0]))
    } else {
        model.find('/').filter(|&cut| cut > 0).and_then(|cut| {
            let p = saved.iter().find(|p| p.id == model[..cut])?;
            Some((p, p.models.iter().find(|m| m.id == model[cut + 1..])?))
        })
    };
    let Some((p, m)) = found else {
        return Err(if model.is_empty() {
            "unknown model: add an API provider in Settings".to_owned()
        } else {
            format!("unknown model {model}: no API provider in Settings has it")
        });
    };
    let params = if effort.is_empty() {
        Map::new()
    } else {
        let e = m.efforts.iter().find(|e| e.name == effort);
        e.ok_or_else(|| format!("invalid model effort {effort} for {}/{}", p.id, m.id))?
            .params
            .clone()
    };
    Ok(ApiTarget {
        id: format!("{}/{}", p.id, m.id),
        base_url: p.base_url.clone(),
        api_key: p.api_key.clone(),
        model: m.id.clone(),
        params,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn key(b: &Value) -> Option<&'static str> {
        parse_provider(b).err().map(|e| e.key)
    }

    #[test]
    fn a_provider_keeps_each_models_own_efforts_and_the_json_each_one_sends() {
        let input = json!({
            "name": " Local ",
            "baseUrl": "http://127.0.0.1:1234/v1",
            "models": [{ "id": "qwen/coder", "label": "", "efforts": [{ "name": "deep", "params": { "reasoning_effort": "high", "top_p": 0.9 } }] }],
        });
        let parsed = parse_provider(&input).unwrap();
        assert_eq!(parsed.name, "Local");
        assert_eq!(parsed.models[0].efforts[0].params["top_p"], json!(0.9));
        // A key left out keeps the saved one; a key sent is kept, even blank.
        assert_eq!(parsed.api_key, None);
        let mut with = input.clone();
        with["apiKey"] = json!("");
        assert_eq!(parse_provider(&with).unwrap().api_key.as_deref(), Some(""));
    }

    #[test]
    fn a_provider_with_a_bad_url_model_effort_or_duplicate_is_refused() {
        let ok = json!({ "name": "p", "baseUrl": "https://x.dev/v1", "models": [] });
        let model = |m: Value| {
            let mut m_full = json!({ "id": "m", "label": "", "efforts": [] });
            m_full.as_object_mut().unwrap().extend(m.as_object().unwrap().clone());
            json!({ "name": "p", "baseUrl": "https://x.dev/v1", "models": [m_full] })
        };
        assert_eq!(key(&ok), None);
        assert_eq!(
            key(&json!({ "name": " ", "baseUrl": "https://x.dev/v1", "models": [] })),
            Some("err.providerName")
        );
        assert_eq!(
            key(&json!({ "name": "p", "baseUrl": "ftp://x", "models": [] })),
            Some("err.baseUrl")
        );
        assert_eq!(
            key(&json!({ "name": "p", "baseUrl": "https://a b", "models": [] })),
            Some("err.baseUrl")
        );
        assert_eq!(key(&model(json!({ "id": "a b" }))), Some("err.modelId"));
        assert_eq!(
            key(&model(json!({ "efforts": [{ "name": "x y", "params": {} }] }))),
            Some("err.effortName")
        );
        assert_eq!(
            key(&model(json!({ "efforts": [{ "name": "x", "params": [] }] }))),
            Some("err.effortParams")
        );
        assert_eq!(
            key(&model(json!({ "efforts": [{ "name": "x", "params": null }] }))),
            Some("err.effortParams")
        );
        let twice = json!([{ "name": "x", "params": {} }, { "name": "x", "params": {} }]);
        assert_eq!(key(&model(json!({ "efforts": twice }))), Some("err.duplicate"));
        let models = json!([{ "id": "m", "efforts": [] }, { "id": "m", "efforts": [] }]);
        assert_eq!(
            key(&json!({ "name": "p", "baseUrl": "https://x.dev/v1", "models": models })),
            Some("err.duplicate")
        );
        assert_eq!(
            key(&json!({ "name": 5, "baseUrl": "https://x.dev/v1", "models": [] })),
            Some("err.text")
        );
        assert_eq!(
            key(&json!({ "name": "p", "baseUrl": "https://x.dev/v1", "models": {} })),
            Some("err.list")
        );
        let err = parse_provider(&model(json!({ "efforts": [{ "name": "x y", "params": {} }] }))).unwrap_err();
        assert_eq!(
            err.to_string(),
            "Effort \"x y\" is not allowed. Use 1 to 32 of a-z, A-Z, 0-9, ., _ or -"
        );
    }

    /// `parseProvider` answered each of these inputs in `desktop/tools/api-goldens.ts`.
    #[test]
    fn parse_provider_answers_as_the_typescript_did() {
        let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../fixtures/golden/api-tools.json");
        let golden: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        let cases = golden["providers"].as_array().unwrap();
        let mut wrong = Vec::new();
        for case in cases {
            let out = match parse_provider(&case["input"]) {
                Ok(parsed) => json!({ "ok": parsed }),
                Err(err) if err.params.is_empty() => json!({ "key": err.key }),
                Err(err) => json!({ "key": err.key, "params": err.params }),
            };
            if out != case["out"] {
                wrong.push(format!("{}\n  ts  : {}\n  rust: {out}", case["input"], case["out"]));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {} differ:\n{}",
            wrong.len(),
            cases.len(),
            wrong.join("\n")
        );
    }

    fn input(name: &str, models: &[&str]) -> ProviderInput {
        let models = models
            .iter()
            .map(|id| ProviderModel {
                id: (*id).to_owned(),
                label: String::new(),
                efforts: vec![ProviderEffort {
                    name: "high".into(),
                    params: json!({ "reasoning_effort": "high" }).as_object().unwrap().clone(),
                }],
            })
            .collect();
        ProviderInput {
            name: name.into(),
            base_url: "http://127.0.0.1:1/v1".into(),
            api_key: None,
            models,
        }
    }

    #[test]
    fn providers_get_ids_from_their_names_and_keep_their_keys_to_themselves() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        assert!(list_providers(data).unwrap().is_empty());
        let a = add_provider(
            data,
            ProviderInput {
                api_key: Some("sk-secret".into()),
                ..input("My Local!", &["m1"])
            },
        );
        let a = a.unwrap();
        assert_eq!((a.id.as_str(), a.has_key), ("my-local", true));
        assert_eq!(add_provider(data, input("My Local", &[])).unwrap().id, "my-local-2");
        assert_eq!(add_provider(data, input("!!!", &[])).unwrap().id, "provider");
        let long = add_provider(data, input(&"x".repeat(40), &[])).unwrap();
        assert_eq!(long.id, "x".repeat(32));
        // The page never sees the key, and the file keeps it as text, indented by two spaces.
        assert!(
            !serde_json::to_string(&list_providers(data).unwrap())
                .unwrap()
                .contains("sk-secret")
        );
        let file = std::fs::read_to_string(data.join("providers.json")).unwrap();
        assert!(file.contains("\"apiKey\": \"sk-secret\""), "{file}");

        // An update without a key keeps it; "" removes it.
        let kept = update_provider(data, "my-local", input("Renamed", &["m2"]))
            .unwrap()
            .unwrap();
        assert_eq!(
            (kept.name.as_str(), kept.has_key, kept.models[0].id.as_str()),
            ("Renamed", true, "m2")
        );
        let cleared = ProviderInput {
            api_key: Some(String::new()),
            ..input("Renamed", &["m2"])
        };
        assert!(!update_provider(data, "my-local", cleared).unwrap().unwrap().has_key);
        assert!(update_provider(data, "nope", input("x", &[])).unwrap().is_none());
        assert!(delete_provider(data, "my-local-2").unwrap());
        assert!(!delete_provider(data, "my-local-2").unwrap());
        assert_eq!(list_providers(data).unwrap().len(), 3);
    }

    #[test]
    fn a_providers_file_that_does_not_parse_is_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("providers.json"), "not json").unwrap();
        assert!(add_provider(dir.path(), input("x", &[])).is_err());
        assert_eq!(
            std::fs::read_to_string(dir.path().join("providers.json")).unwrap(),
            "not json"
        );
    }

    #[test]
    fn the_catalog_and_the_resolver_name_models_by_provider() {
        let dir = tempfile::tempdir().unwrap();
        let data = dir.path();
        assert_eq!(
            resolve_api(data, "", "").unwrap_err(),
            "unknown model: add an API provider in Settings"
        );
        add_provider(data, input("Empty", &[])).unwrap();
        let mut p = input("Local", &["a/b", "c"]);
        p.models[1].efforts.clear();
        p.api_key = Some("k".into());
        add_provider(data, p).unwrap();

        let catalog = api_catalog(data).unwrap();
        assert_eq!(catalog.efforts, ["high"]);
        let labels: Vec<_> = catalog
            .models
            .iter()
            .map(|m| (m.id.as_str(), m.label.as_str()))
            .collect();
        assert_eq!(labels, [("local/a/b", "Local · a/b"), ("local/c", "Local · c")]);
        assert_eq!(catalog.models[1].efforts, Some(vec![]));

        // An empty model is the first model of the first provider that has one.
        let first = resolve_api(data, "", "").unwrap();
        assert_eq!(
            (first.id.as_str(), first.model.as_str(), first.api_key.as_str()),
            ("local/a/b", "a/b", "k")
        );
        let high = resolve_api(data, "local/a/b", "high").unwrap();
        assert_eq!(high.params["reasoning_effort"], json!("high"));
        assert!(resolve_api(data, "local/c", "").unwrap().params.is_empty());
        assert_eq!(
            resolve_api(data, "local/c", "high").unwrap_err(),
            "invalid model effort high for local/c"
        );
        for model in ["nope", "/a", "nope/a", "local/zzz"] {
            assert_eq!(
                resolve_api(data, model, "").unwrap_err(),
                format!("unknown model {model}: no API provider in Settings has it")
            );
        }
        assert!(!format!("{first:?}").contains("api_key"));
    }
}

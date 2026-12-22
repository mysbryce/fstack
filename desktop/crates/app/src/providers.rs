//! `components/settings/provider-settings.tsx`: the OpenAI-compatible providers the API agent can run on.

use crate::backend::{self, Env};
use crate::prefs;
use crate::settings::Settings;
use crate::ui::{
    BtnSize, Button, Dialog, Size, TextArea, TextField, Tw, Ui, Variant, autofocus, dialog_footer, dialog_header,
    field, hint_relaxed, icon, legend,
};
use fstack_core::{Param, Provider};
use gpui_kit::component::input::{Enter, InputEvent, InputState, TextareaState};
use gpui_kit::*;
use serde_json::{Value, json};

pub enum ProviderEvent {
    Saved,
    Closed,
}

impl EventEmitter<ProviderEvent> for ProviderForm {}

/// An effort's JSON is edited as text and parsed on save.
struct EffortDraft {
    name: Entity<InputState>,
    params: Entity<TextareaState>,
}

/// A model as the form starts it: id, label, and each effort's name and JSON.
type ModelSeed = (String, String, Vec<(String, String)>);

struct ModelDraft {
    id: Entity<InputState>,
    label: Entity<InputState>,
    efforts: Vec<EffortDraft>,
}

pub struct ProviderForm {
    env: Env,
    existing: Option<Provider>,
    name: Entity<InputState>,
    base_url: Entity<InputState>,
    api_key: Entity<InputState>,
    models: Vec<ModelDraft>,
    error: Option<String>,
}

/// `effortJson`: what a new effort's JSON starts as, which follows its name until the user writes their own.
pub fn effort_json(name: &str) -> String {
    json!({ "reasoning_effort": name }).to_string()
}

fn text(
    window: &mut Window,
    cx: &mut Context<ProviderForm>,
    placeholder: SharedString,
    value: &str,
) -> Entity<InputState> {
    cx.new(|cx| {
        let mut state = InputState::new(window, cx).placeholder(crate::ui::placeholder(&placeholder));
        if !value.is_empty() {
            state.set_value(value.to_owned(), window, cx);
        }
        state
    })
}

impl ProviderForm {
    pub fn new(env: Env, existing: Option<Provider>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let locale = prefs::get(cx).locale;
        let t = |key: &str| SharedString::from(fstack_core::translate(locale, key, None));
        let name = text(window, cx, t("prov.namePh"), existing.as_ref().map_or("", |p| &p.name));
        let base_url = text(
            window,
            cx,
            "https://api.example.com/v1".into(),
            existing.as_ref().map_or("", |p| &p.base_url),
        );
        let api_key = cx.new(|cx| {
            InputState::new(window, cx)
                .masked(true)
                .placeholder(crate::ui::placeholder(&t(
                    if existing.as_ref().is_some_and(|p| p.has_key) {
                        "prov.keyKeep"
                    } else {
                        "prov.keyNone"
                    },
                )))
        });
        let mut form = ProviderForm {
            env,
            name,
            base_url,
            api_key,
            models: Vec::new(),
            error: None,
            existing: None,
        };
        let drafts: Vec<ModelSeed> = match &existing {
            Some(p) => p
                .models
                .iter()
                .map(|m| {
                    (
                        m.id.clone(),
                        m.label.clone(),
                        m.efforts
                            .iter()
                            .map(|e| (e.name.clone(), Value::Object(e.params.clone()).to_string()))
                            .collect(),
                    )
                })
                .collect(),
            None => vec![(String::new(), String::new(), Vec::new())],
        };
        for (id, label, efforts) in drafts {
            let mut model = form.model(&id, &label, window, cx);
            for (name, params) in efforts {
                let effort = form.effort(&name, &params, window, cx);
                model.efforts.push(effort);
            }
            form.models.push(model);
        }
        form.existing = existing;
        autofocus(&form.name, window, cx);
        form
    }

    fn model(&self, id: &str, label: &str, window: &mut Window, cx: &mut Context<Self>) -> ModelDraft {
        let locale = prefs::get(cx).locale;
        let t = |key: &str| SharedString::from(fstack_core::translate(locale, key, None));
        ModelDraft {
            id: text(window, cx, t("prov.modelId"), id),
            label: text(window, cx, t("prov.modelLabel"), label),
            efforts: Vec::new(),
        }
    }

    fn effort(&self, name: &str, params: &str, window: &mut Window, cx: &mut Context<Self>) -> EffortDraft {
        let locale = prefs::get(cx).locale;
        let t = |key: &str| SharedString::from(fstack_core::translate(locale, key, None));
        let name_box = text(window, cx, t("prov.effortName"), name);
        let params_box = cx.new(|cx| {
            let mut state = TextareaState::new(window, cx).auto_grow(1, 8);
            if !params.is_empty() {
                state.set_value(params.to_owned(), window, cx);
            }
            state
        });
        // The JSON follows the name until the user writes their own.
        let follower = params_box.clone();
        let mut seen = name.to_owned();
        cx.subscribe_in(&name_box, window, move |_, state, event: &InputEvent, window, cx| {
            if !matches!(event, InputEvent::Change) {
                return;
            }
            let now = state.read(cx).value().to_string();
            let follows = follower.read(cx).value().as_ref() == effort_json(&seen);
            if follows {
                follower.update(cx, |s, cx| s.set_value(effort_json(&now), window, cx));
            }
            seen = now;
        })
        .detach();
        EffortDraft {
            name: name_box,
            params: params_box,
        }
    }

    /// The body `save_provider` checks, or what is wrong with an effort's JSON.
    fn body(&self, cx: &App, locale: fstack_core::Locale) -> Result<Value, String> {
        let mut models = Vec::new();
        for m in &self.models {
            let (id, label) = (
                m.id.read(cx).value().trim().to_owned(),
                m.label.read(cx).value().trim().to_owned(),
            );
            if id.is_empty() && label.is_empty() && m.efforts.is_empty() {
                continue;
            }
            let mut efforts = Vec::new();
            for e in &m.efforts {
                let name = e.name.read(cx).value().trim().to_owned();
                let raw = e.params.read(cx).value().trim().to_owned();
                let parsed: Option<Value> = serde_json::from_str(if raw.is_empty() { "{}" } else { &raw }).ok();
                match parsed {
                    Some(params @ Value::Object(_)) => efforts.push(json!({ "name": name, "params": params })),
                    _ => {
                        let params = [("name".to_owned(), Param::from(format!("{id} · {name}")))]
                            .into_iter()
                            .collect();
                        return Err(fstack_core::translate(locale, "prov.badJson", Some(&params)));
                    }
                }
            }
            models.push(json!({ "id": id, "label": label, "efforts": efforts }));
        }
        let key = self.api_key.read(cx).value().trim().to_owned();
        let mut body = json!({
            "name": self.name.read(cx).value().to_string(),
            "baseUrl": self.base_url.read(cx).value().to_string(),
            "models": models,
        });
        // A blank key field keeps the saved key.
        if !key.is_empty() || self.existing.is_none() {
            body["apiKey"] = Value::String(key);
        }
        Ok(body)
    }

    fn save(&mut self, cx: &mut Context<Self>) {
        let locale = prefs::get(cx).locale;
        let body = match self.body(cx, locale) {
            Ok(body) => body,
            Err(message) => {
                self.error = Some(message);
                return cx.notify();
            }
        };
        match backend::save_provider(&self.env, self.existing.as_ref().map(|p| p.id.as_str()), &body) {
            Ok(_) => cx.emit(ProviderEvent::Saved),
            Err(err) => {
                self.error = Some(err.text(locale));
                cx.notify();
            }
        }
    }
}

impl Render for ProviderForm {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let ui = &Ui::new(window, cx);
        let tk = ui.tk;
        let editing = self.existing.is_some();
        let this = cx.entity();
        let close = move |_: &mut Window, cx: &mut App| this.update(cx, |_, cx| cx.emit(ProviderEvent::Closed));
        let models = self.models.iter().enumerate().map(|(i, m)| {
            let efforts = m.efforts.iter().enumerate().map(|(k, e)| {
                div()
                    .flex()
                    .items_start()
                    .gap(ui.r(0.5))
                    .child(
                        div()
                            .flex_none()
                            .w(ui.r(8.))
                            .child(TextField::new(ui, format!("m{i}e{k}-name"), &e.name).mono()),
                    )
                    .child(
                        div().flex_1().min_w_0().child(
                            TextArea::new(ui, format!("m{i}e{k}-params"), &e.params)
                                .mono()
                                .min_h(2.25),
                        ),
                    )
                    .child(
                        Button::new(SharedString::from(format!("m{i}e{k}-remove")), ui)
                            .tip(ui.t("prov.removeEffort"))
                            .variant(Variant::Ghost)
                            .size(BtnSize::Icon)
                            .on_click(cx.listener(move |this, _, _, cx| {
                                this.models[i].efforts.remove(k);
                                cx.notify();
                            }))
                            .child(icon("x", ui.r(1.), tk.foreground)),
                    )
            });
            div()
                .flex()
                .flex_col()
                .gap(ui.r(0.5))
                .rounded(ui.radius(1.4))
                .border_1()
                .border_color(tk.border)
                .p(ui.r(0.75))
                .child(
                    div()
                        .flex()
                        .gap(ui.r(0.5))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(TextField::new(ui, format!("m{i}-id"), &m.id).mono()),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(TextField::new(ui, format!("m{i}-label"), &m.label)),
                        )
                        .child(
                            Button::new(SharedString::from(format!("m{i}-remove")), ui)
                                .tip(ui.t("prov.removeModel"))
                                .variant(Variant::Ghost)
                                .size(BtnSize::Icon)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.models.remove(i);
                                    cx.notify();
                                }))
                                .child(icon("x", ui.r(1.), tk.foreground)),
                        ),
                )
                .children(m.efforts.is_empty().then(|| {
                    div()
                        .text(ui, Size::Xs)
                        .text_color(tk.muted_foreground)
                        .child(ui.t("prov.noEfforts"))
                }))
                .children(efforts)
                .child(
                    div().flex().child(
                        Button::new(SharedString::from(format!("m{i}-add-effort")), ui)
                            .variant(Variant::Ghost)
                            .size(BtnSize::Sm)
                            .pill()
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let effort = this.effort("", &effort_json(""), window, cx);
                                this.models[i].efforts.push(effort);
                                cx.notify();
                            }))
                            .child(icon("plus", ui.r(0.875), tk.foreground))
                            .child(ui.t("prov.addEffort")),
                    ),
                )
        });
        let form = div()
            // The page's form is sent by Enter in any one-line box; a box of many lines keeps the key.
            .on_action(cx.listener(|this, _: &Enter, _, cx| this.save(cx)))
            .flex()
            .flex_col()
            .gap(ui.r(1.))
            .child(field(
                ui,
                ui.t("prov.name"),
                None,
                TextField::new(ui, "prov-name", &self.name),
            ))
            .child(field(
                ui,
                ui.t("prov.baseUrl"),
                Some(ui.t("prov.baseUrlHint")),
                TextField::new(ui, "prov-url", &self.base_url).mono(),
            ))
            .child(field(
                ui,
                ui.t("prov.apiKey"),
                Some(ui.t("prov.keyHintApp")),
                TextField::new(ui, "prov-key", &self.api_key).mono(),
            ))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(ui.r(0.75))
                    // A fieldset's legend is not a grid item: its `mb-1` is all that separates it from the first row.
                    .child(legend(ui, ui.t("prov.models")).mb(ui.r(0.25) - ui.r(0.75)))
                    .child(hint_relaxed(ui, ui.t("prov.modelsHint")))
                    .children(models)
                    .child(
                        div().flex().child(
                            Button::new("provider-add-model", ui)
                                .variant(Variant::Outline)
                                .size(BtnSize::Sm)
                                .pill()
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let model = this.model("", "", window, cx);
                                    this.models.push(model);
                                    cx.notify();
                                }))
                                .child(icon("plus", ui.r(0.875), tk.foreground))
                                .child(ui.t("prov.addModel")),
                        ),
                    ),
            )
            .children(self.error.clone().map(|error| {
                div()
                    .rounded(ui.radius(1.))
                    .bg(tk.muted)
                    .px(ui.r(0.75))
                    .py(ui.r(0.5))
                    .text(ui, Size::Xs)
                    .child(error)
            }));
        Dialog::new(ui, "provider", close)
            .max_w(42.)
            .max_h(0.9)
            .child(dialog_header(
                ui,
                ui.t(if editing { "prov.edit" } else { "prov.add" }),
                ui.t("prov.dialogDesc"),
                None,
            ))
            .child(form)
            .child(
                dialog_footer(ui)
                    .justify_end()
                    .child(
                        Button::new("provider-cancel", ui)
                            .variant(Variant::Outline)
                            .pill()
                            .on_click(cx.listener(|_, _, _, cx| cx.emit(ProviderEvent::Closed)))
                            .child(ui.t("common.cancel")),
                    )
                    .child(
                        Button::new("provider-save", ui)
                            .pill()
                            .on_click(cx.listener(|this, _, _, cx| this.save(cx)))
                            .child(ui.t("common.save")),
                    ),
            )
    }
}

/// The page's `ProviderSettings`: the providers in a list, and a button that adds one.
pub fn list(ui: &Ui, settings: &Settings, cx: &mut Context<Settings>) -> Vec<AnyElement> {
    let tk = ui.tk;
    let (list, error) = match &settings.providers {
        Ok(list) => (list.clone(), settings.removal.as_ref().map(|err| err.text(ui.locale))),
        Err(err) => (Vec::new(), Some(err.text(ui.locale))),
    };
    let rows = list.into_iter().map(|p| {
        let (edit, remove) = (p.clone(), p.clone());
        let models = if p.models.is_empty() {
            ui.t("prov.noModels").to_string()
        } else {
            p.models
                .iter()
                .map(|m| format!("{}/{}", p.id, m.id))
                .collect::<Vec<_>>()
                .join(", ")
        };
        div()
            .id(SharedString::from(format!("provider-{}", p.id)))
            .flex()
            .items_center()
            .gap(ui.r(0.75))
            .rounded(ui.radius(1.4))
            .border_1()
            .border_color(tk.border)
            .p(ui.r(0.75))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .flex_1()
                    .min_w_0()
                    .gap(ui.r(0.125))
                    .child(div().truncate().text(ui, Size::Sm).medium().child(p.name.clone()))
                    .child(
                        div()
                            .truncate()
                            .mono(ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .child(p.base_url.clone()),
                    )
                    .child(
                        div()
                            .truncate()
                            .text(ui, Size::Xs)
                            .text_color(tk.muted_foreground)
                            .child(format!(
                                "{models} · {}",
                                ui.t(if p.has_key { "prov.hasKey" } else { "prov.noKey" })
                            )),
                    ),
            )
            .child(
                Button::new(SharedString::from(format!("provider-edit-{}", p.id)), ui)
                    .tip(ui.t("prov.edit"))
                    .variant(Variant::Ghost)
                    .size(BtnSize::Icon)
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.edit_provider(Some(edit.clone()), window, cx)),
                    )
                    .child(icon("pencil", ui.r(1.), tk.foreground)),
            )
            .child(
                Button::new(SharedString::from(format!("provider-delete-{}", p.id)), ui)
                    .tip(ui.t("prov.delete"))
                    .variant(Variant::Ghost)
                    .size(BtnSize::Icon)
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.confirm = Some(remove.clone());
                        cx.notify();
                    }))
                    .child(icon("trash", ui.r(1.), tk.foreground)),
            )
    });
    let has_rows = settings.providers.as_ref().is_ok_and(|l| !l.is_empty());
    vec![
        div()
            .flex()
            .flex_col()
            .gap(ui.r(1.25))
            .child(
                div()
                    .text(ui, Size::Sm)
                    .line_height(relative(1.625))
                    .text_color(tk.muted_foreground)
                    .child(ui.t("prov.descApp")),
            )
            .children(error.map(|error| {
                div()
                    .rounded(ui.radius(1.))
                    .bg(tk.muted)
                    .px(ui.r(0.75))
                    .py(ui.r(0.5))
                    .text(ui, Size::Xs)
                    .child(error)
            }))
            .children(has_rows.then(|| div().flex().flex_col().gap(ui.r(0.5)).children(rows)))
            .child(
                div().flex().child(
                    Button::new("provider-add", ui)
                        .variant(Variant::Outline)
                        .pill()
                        .on_click(cx.listener(|this, _, window, cx| this.edit_provider(None, window, cx)))
                        .child(icon("plus", ui.r(1.), tk.foreground))
                        .child(ui.t("prov.add")),
                ),
            )
            .into_any_element(),
    ]
}

/// The page asks with `window.confirm`; a window of the app's own look asks here.
pub fn confirm_delete(ui: &Ui, provider: &Provider, cx: &mut Context<Settings>) -> impl IntoElement {
    let this = cx.entity();
    let id = provider.id.clone();
    let cancel = {
        let this = this.clone();
        move |_: &mut Window, cx: &mut App| this.update(cx, |s, cx| s.close_confirm(cx))
    };
    Dialog::new(ui, "provider-confirm", cancel)
        .child(dialog_header(
            ui,
            ui.t("prov.delete"),
            ui.tp("prov.deleteConfirm", &[("name", Param::from(provider.name.as_str()))]),
            None,
        ))
        .child(
            dialog_footer(ui)
                .justify_end()
                .child(
                    Button::new("provider-confirm-cancel", ui)
                        .variant(Variant::Outline)
                        .pill()
                        .on_click(cx.listener(|this, _, _, cx| this.close_confirm(cx)))
                        .child(ui.t("common.cancel")),
                )
                .child(
                    Button::new("provider-confirm-delete", ui)
                        .pill()
                        .on_click(move |_, _, cx| {
                            let id = id.clone();
                            this.update(cx, |s, cx| s.remove_provider(&id, cx))
                        })
                        .child(ui.t("prov.delete")),
                ),
        )
}

#[cfg(test)]
mod tests {
    // Explicit, not `super::*`: that brings gpui's `test` attribute, which shadows the built-in.
    use super::{ProviderForm, effort_json};
    use crate::backend::{self, Env};
    use crate::prefs::{self, Prefs};
    use fstack_core::Provider;
    use gpui_kit::{AppContext as _, Context, Entity, IntoElement, Render, TestAppContext, Window, WindowHandle, div};

    struct Host;

    impl Render for Host {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
        }
    }

    #[test]
    fn a_new_effort_starts_as_its_names_json() {
        assert_eq!(effort_json("low"), r#"{"reasoning_effort":"low"}"#);
    }

    fn open(
        cx: &mut TestAppContext,
        existing: Option<Provider>,
    ) -> (WindowHandle<Host>, Entity<ProviderForm>, Env, tempfile::TempDir) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(Prefs::default(), None, cx);
        });
        let window = cx.add_window(|_, _| Host);
        let form_env = env.clone();
        let form = window
            .update(cx, |_, window, cx| {
                cx.new(|cx| ProviderForm::new(form_env, existing, window, cx))
            })
            .unwrap();
        (window, form, env, data)
    }

    #[gpui_kit::test]
    fn a_provider_is_saved_through_the_runtime_and_a_blank_key_keeps_the_old_one(cx: &mut TestAppContext) {
        let (window, form, env, _data) = open(cx, None);
        window
            .update(cx, |_, window, cx| {
                form.update(cx, |form, cx| {
                    form.name.update(cx, |s, cx| s.set_value("Local LLM", window, cx));
                    form.base_url
                        .update(cx, |s, cx| s.set_value("http://127.0.0.1:11434/v1", window, cx));
                    form.api_key.update(cx, |s, cx| s.set_value("secret", window, cx));
                    form.save(cx);
                });
            })
            .unwrap();
        cx.run_until_parked();
        let saved = backend::providers(&env).unwrap();
        assert_eq!(saved.len(), 1);
        assert_eq!(saved[0].name, "Local LLM");
        assert!(form.read_with(cx, |form, _| form.error.is_none()));

        // Editing it with the key field left blank sends no key: the server keeps the one it has.
        let (window, edit, env2, _d) = open(cx, Some(saved[0].clone()));
        let body = window
            .update(cx, |_, _, cx| edit.read(cx).body(cx, fstack_core::Locale::En))
            .unwrap()
            .unwrap();
        assert!(body.get("apiKey").is_none());
        drop(env2);
    }

    #[gpui_kit::test]
    fn a_refused_provider_shows_why(cx: &mut TestAppContext) {
        let (window, form, env, _data) = open(cx, None);
        window
            .update(cx, |_, _, cx| form.update(cx, |form, cx| form.save(cx)))
            .unwrap();
        cx.run_until_parked();
        assert!(
            form.read_with(cx, |form, _| form.error.is_some()),
            "a provider with no name is refused"
        );
        assert!(backend::providers(&env).unwrap().is_empty());
    }

    #[gpui_kit::test]
    fn enter_in_a_one_line_box_saves_the_provider(cx: &mut TestAppContext) {
        let data = tempfile::tempdir().unwrap();
        let env = Env::offline(data.path().to_path_buf(), data.path().join("home")).unwrap();
        cx.update(|cx| {
            crate::init(cx);
            prefs::init(Prefs::default(), None, cx);
        });
        let form_env = env.clone();
        let window = cx.add_window(|window, cx| ProviderForm::new(form_env, None, window, cx));
        window
            .update(cx, |form, window, cx| {
                form.base_url
                    .update(cx, |s, cx| s.set_value("http://127.0.0.1:11434/v1", window, cx));
                form.name.update(cx, |s, cx| s.focus(window, cx));
            })
            .unwrap();
        cx.run_until_parked();
        cx.simulate_input(window.into(), "Local");
        cx.simulate_keystrokes(window.into(), "enter");
        cx.run_until_parked();
        assert_eq!(backend::providers(&env).unwrap().len(), 1);
    }
}

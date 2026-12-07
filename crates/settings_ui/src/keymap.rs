use std::rc::Rc;

use gpui::{Action, App, DummyKeyboardMapper, KeyBinding, KeyBindingContextPredicate, NoAction};
use serde::{Deserialize, Serialize};
use session::Session;

#[derive(Clone, PartialEq, Eq, Debug, Default, Serialize, Deserialize)]
pub struct KeymapOverrides {
    #[serde(default)]
    pub overrides: Vec<Override>,
}

#[derive(Clone, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Override {
    pub action: String,
    #[serde(default)]
    pub context: Option<String>,
    #[serde(default)]
    pub default: Option<String>,
    #[serde(default)]
    pub keys: Option<String>,
}

fn predicate(context: Option<&str>) -> Option<Option<Rc<KeyBindingContextPredicate>>> {
    match context {
        None => Some(None),
        Some(context) => KeyBindingContextPredicate::parse(context)
            .ok()
            .map(|predicate| Some(Rc::new(predicate))),
    }
}

fn binding(keys: &str, action: Box<dyn Action>, context: Option<&str>) -> Option<KeyBinding> {
    let predicate = predicate(context)?;
    KeyBinding::load(keys, action, predicate, false, None, &DummyKeyboardMapper).ok()
}

fn bind(keys: &str, action: &str, context: Option<&str>, cx: &mut App) -> bool {
    let Ok(action) = cx.build_action(action, None) else {
        return false;
    };
    match binding(keys, action, context) {
        Some(binding) => {
            cx.bind_keys([binding]);
            true
        }
        None => false,
    }
}

fn disable(keys: &str, context: Option<&str>, cx: &mut App) {
    if let Some(binding) = binding(keys, Box::new(NoAction), context) {
        cx.bind_keys([binding]);
    }
}

pub fn can_rebind(action: &str, cx: &App) -> bool {
    cx.build_action(action, None).is_ok()
}

fn load(cx: &App) -> KeymapOverrides {
    Session::try_global(cx)
        .map(|session| {
            session
                .read(cx)
                .storage()
                .load_keymap::<KeymapOverrides>()
                .value
        })
        .unwrap_or_default()
}

fn save(overrides: &KeymapOverrides, cx: &App) {
    if let Some(session) = Session::try_global(cx)
        && let Err(error) = session.read(cx).storage().save_keymap(overrides)
    {
        eprintln!("cryo: failed to save the keymap: {error}");
    }
}

pub fn apply_saved(cx: &mut App) {
    for entry in load(cx).overrides {
        if let Some(default) = entry.default.as_deref() {
            disable(default, entry.context.as_deref(), cx);
        }
        if let Some(keys) = entry.keys.as_deref() {
            bind(keys, &entry.action, entry.context.as_deref(), cx);
        }
    }
}

pub fn rebind(
    action: &str,
    contexts: &[Option<String>],
    current: &str,
    keys: Option<&str>,
    cx: &mut App,
) -> bool {
    if let Some(keys) = keys
        && contexts
            .iter()
            .any(|context| binding(keys, Box::new(NoAction), context.as_deref()).is_none())
    {
        return false;
    }
    let mut saved = load(cx);
    for context in contexts {
        disable(current, context.as_deref(), cx);
        if let Some(keys) = keys {
            bind(keys, action, context.as_deref(), cx);
        }
        let existing = saved.overrides.iter_mut().find(|entry| {
            entry.action == action
                && entry.context == *context
                && entry.keys.as_deref() == Some(current)
        });
        match existing {
            Some(entry) => entry.keys = keys.map(str::to_string),
            None => saved.overrides.push(Override {
                action: action.to_string(),
                context: context.clone(),
                default: Some(current.to_string()),
                keys: keys.map(str::to_string),
            }),
        }
    }
    saved
        .overrides
        .retain(|entry| entry.default.is_some() || entry.keys.is_some());
    save(&saved, cx);
    true
}

pub fn customized(action: &str, contexts: &[Option<String>], current: &str, cx: &App) -> bool {
    load(cx).overrides.iter().any(|entry| {
        entry.action == action
            && contexts.contains(&entry.context)
            && entry.keys.as_deref() == Some(current)
    })
}

pub fn reset(action: &str, contexts: &[Option<String>], current: &str, cx: &mut App) {
    let mut saved = load(cx);
    saved.overrides.retain(|entry| {
        let matches = entry.action == action
            && contexts.contains(&entry.context)
            && entry.keys.as_deref() == Some(current);
        if matches {
            if let Some(keys) = entry.keys.as_deref() {
                disable(keys, entry.context.as_deref(), cx);
            }
            if let Some(default) = entry.default.as_deref() {
                bind(default, &entry.action, entry.context.as_deref(), cx);
            }
        }
        !matches
    });
    save(&saved, cx);
}

pub fn reset_all(cx: &mut App) {
    let saved = load(cx);
    for entry in &saved.overrides {
        if let Some(keys) = entry.keys.as_deref() {
            disable(keys, entry.context.as_deref(), cx);
        }
        if let Some(default) = entry.default.as_deref() {
            bind(default, &entry.action, entry.context.as_deref(), cx);
        }
    }
    save(&KeymapOverrides::default(), cx);
}

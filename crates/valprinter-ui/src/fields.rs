//! Form controls shared by the tabs.

use leptos::prelude::*;
use valprinter_core::job::{ColorMode, PrintQuality, PrintSettings};
use valprinter_core::media::MediaSize;

use crate::icons::Icon;

pub const COLORS: &[(ColorMode, &str)] = &[
    (ColorMode::Color, "Berwarna"),
    (ColorMode::Grayscale, "Hitam putih"),
];

pub const QUALITIES: &[(PrintQuality, &str)] = &[
    (PrintQuality::Draft, "Hemat tinta"),
    (PrintQuality::Normal, "Normal"),
    (PrintQuality::Best, "Terbaik"),
];

/// Paper sizes with their measures, as `A4 · 210 × 297 mm`.
pub fn sizes(all: &[MediaSize]) -> Vec<(MediaSize, String)> {
    all.iter()
        .map(|&media| {
            // The card itself; its scan has some room around it.
            if media == MediaSize::Card {
                return (media, format!("{} · 85,6 × 54 mm", media.label()));
            }
            let (width, height) = media.tenth_mm();
            let label = format!("{} · {} × {} mm", media.label(), width / 10, height / 10);
            (media, label)
        })
        .collect()
}

/// A few choices side by side.
#[component]
pub fn Segments<T: Copy + PartialEq + Send + Sync + 'static>(
    label: &'static str,
    options: &'static [(T, &'static str)],
    #[prop(into)] value: Signal<T>,
    on_change: impl Fn(T) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    view! {
        <div class="field">
            <span class="label">{label}</span>
            <div class="segments" role="group" aria-label=label>
                {options
                    .iter()
                    .map(|&(option, text)| view! {
                        <button
                            type="button"
                            aria-pressed=move || (value.get() == option).to_string()
                            on:click=move |_| on_change(option)
                        >
                            {text}
                        </button>
                    })
                    .collect_view()}
            </div>
        </div>
    }
}

/// More choices, in a list.
#[component]
pub fn Choice<T: Copy + PartialEq + Send + Sync + 'static>(
    label: &'static str,
    options: Vec<(T, String)>,
    #[prop(into)] value: Signal<T>,
    on_change: impl Fn(T) + 'static,
) -> impl IntoView {
    let values: Vec<T> = options.iter().map(|(option, _)| *option).collect();
    let change = move |ev| {
        let picked = event_target_value(&ev).parse::<usize>().ok();
        if let Some(option) = picked.and_then(|at| values.get(at)) {
            on_change(*option);
        }
    };
    view! {
        <label class="field">
            <span class="label">{label}</span>
            <select class="input" on:change=change>
                {options
                    .into_iter()
                    .enumerate()
                    .map(|(at, (option, text))| view! {
                        <option value=at.to_string() selected=move || value.get() == option>{text}</option>
                    })
                    .collect_view()}
            </select>
        </label>
    }
}

/// How many copies, with minus and plus.
#[component]
pub fn Stepper(
    label: &'static str,
    #[prop(into)] value: Signal<u16>,
    on_change: impl Fn(u16) + Copy + Send + Sync + 'static,
) -> impl IntoView {
    let set = move |n: u16| on_change(n.clamp(1, PrintSettings::MAX_COPIES));
    let typed = move |ev| {
        // An empty or wrong entry falls back to what was there.
        let n = event_target_value(&ev)
            .parse()
            .unwrap_or(value.get_untracked());
        set(n);
        event_target::<web_sys::HtmlInputElement>(&ev)
            .set_value(&value.get_untracked().to_string());
    };
    view! {
        <div class="line">
            <span>{label}</span>
            <div class="stepper">
                <button
                    type="button"
                    aria-label="Kurangi"
                    disabled=move || { value.get() <= 1 }
                    on:click=move |_| set(value.get_untracked().saturating_sub(1))
                >
                    {Icon::Minus.view()}
                </button>
                <input
                    type="text"
                    inputmode="numeric"
                    aria-label=label
                    prop:value=move || value.get().to_string()
                    on:change=typed
                />
                <button
                    type="button"
                    aria-label="Tambah"
                    disabled=move || { value.get() >= PrintSettings::MAX_COPIES }
                    on:click=move |_| set(value.get_untracked() + 1)
                >
                    {Icon::Plus.view()}
                </button>
            </div>
        </div>
    }
}

/// An on/off switch with a line of explanation.
#[component]
pub fn Switch(
    label: &'static str,
    hint: &'static str,
    #[prop(into)] value: Signal<bool>,
    on_change: impl Fn(bool) + 'static,
) -> impl IntoView {
    view! {
        <div class="line">
            <span>
                {label}
                <small>{hint}</small>
            </span>
            <button
                type="button"
                class="switch"
                role="switch"
                aria-label=label
                aria-checked=move || value.get().to_string()
                on:click=move |_| on_change(!value.get_untracked())
            >
                <span></span>
            </button>
        </div>
    }
}

//! Line icons from the V2 mockup.

use leptos::prelude::*;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Icon {
    Print,
    Scan,
    Copy,
    History,
    Settings,
    Refresh,
    Warning,
    Check,
    Previous,
    Next,
    Plus,
    Minus,
    Crop,
    Clear,
    Trash,
}

impl Icon {
    /// SVG paths on a 24 × 24 grid.
    fn paths(self) -> &'static [&'static str] {
        match self {
            Self::Print => &[
                "M6 9V3h12v6",
                "M5 9h14a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2v-4a2 2 0 0 1 2-2z",
                "M6 14h12v7H6z",
            ],
            Self::Scan => &[
                "M3 7V5a2 2 0 0 1 2-2h2M17 3h2a2 2 0 0 1 2 2v2M21 17v2a2 2 0 0 1-2 2h-2M7 21H5a2 2 0 0 1-2-2v-2",
                "M3 12h18",
            ],
            Self::Copy => &[
                "M10 8h9a2 2 0 0 1 2 2v9a2 2 0 0 1-2 2h-9a2 2 0 0 1-2-2v-9a2 2 0 0 1 2-2z",
                "M16 8V5a2 2 0 0 0-2-2H5a2 2 0 0 0-2 2v9a2 2 0 0 0 2 2h3",
            ],
            Self::History => &["M12 3a9 9 0 1 0 0 18a9 9 0 0 0 0-18z", "M12 7v5l3 2"],
            Self::Settings => &[
                "M4 6h9M19 6h1M4 12h3M13 12h7M4 18h11M19 18h1",
                "M16 3.8a2.2 2.2 0 1 0 0 4.4a2.2 2.2 0 0 0 0-4.4zM10 9.8a2.2 2.2 0 1 0 0 4.4a2.2 2.2 0 0 0 0-4.4zM17 15.8a2.2 2.2 0 1 0 0 4.4a2.2 2.2 0 0 0 0-4.4z",
            ],
            Self::Refresh => &[
                "M20 12a8 8 0 0 1-14 5.3M4 12a8 8 0 0 1 14-5.3",
                "M18 2v5h-5M6 22v-5h5",
            ],
            Self::Warning => &["M12 4L2.8 20h18.4z", "M12 10v4.5M12 17.2v.1"],
            Self::Check => &["M5 12.5l4.5 4.5L19 7.5"],
            Self::Previous => &["M15 5l-7 7l7 7"],
            Self::Next => &["M9 5l7 7l-7 7"],
            Self::Plus => &["M12 5v14M5 12h14"],
            Self::Minus => &["M5 12h14"],
            Self::Crop => &["M7 2v13a2 2 0 0 0 2 2h13", "M2 7h13a2 2 0 0 1 2 2v13"],
            Self::Clear => &[
                "M12 8a4 4 0 1 0 0 8a4 4 0 0 0 0-8z",
                "M12 2v3M12 19v3M2 12h3M19 12h3M5 5l2 2M17 17l2 2M19 5l-2 2M7 17l-2 2",
            ],
            Self::Trash => &["M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13", "M10 11v5M14 11v5"],
        }
    }

    pub fn view(self) -> impl IntoView {
        view! {
            <svg
                class="icon"
                viewBox="0 0 24 24"
                fill="none"
                stroke="currentColor"
                stroke-width="1.8"
                stroke-linecap="round"
                stroke-linejoin="round"
                aria-hidden="true"
            >
                {self.paths().iter().map(|d| view! { <path d=*d /> }).collect_view()}
            </svg>
        }
    }
}

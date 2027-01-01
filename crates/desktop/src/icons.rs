use dioxus::prelude::*;

#[component]
pub fn Icon(name: &'static str, #[props(default = 18)] size: u32) -> Element {
    let d = match name {
        "folder" => {
            "M3 18.5v-13A1.5 1.5 0 0 1 4.5 4H10l2 3h7.5A1.5 1.5 0 0 1 21 8.5v10a1.5 1.5 0 0 1-1.5 1.5h-15A1.5 1.5 0 0 1 3 18.5ZM3 10h18"
        }
        "folders" => {
            "M7 14V4a1 1 0 0 1 1-1h4l2 2.5h6a1 1 0 0 1 1 1V14a1.5 1.5 0 0 1-1.5 1.5h-11A1.5 1.5 0 0 1 7 14ZM3 8v10a2 2 0 0 0 2 2h11"
        }
        "drive" => {
            "M3 14l2.5-9A1.5 1.5 0 0 1 7 4h10a1.5 1.5 0 0 1 1.5 1L21 14m-18 0a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v4a2 2 0 0 1-2 2H5a2 2 0 0 1-2-2ZM7 16h.1M11 16h.1"
        }
        "activity" => "M2 12h5l3-9 4 18 3-9h5",
        "sun" => {
            "M17 12a5 5 0 1 1-10 0 5 5 0 0 1 10 0ZM12 2v2m0 16v2M2 12h2m16 0h2M5 5l1.35 1.35m11.3 11.3L19 19M5 19l1.35-1.35m11.3-11.3L19 5"
        }
        "moon" => "M20.7 14a9 9 0 1 1-10.8-10.7A7.4 7.4 0 0 0 20.7 14Z",
        "settings" => {
            "m9 5 1-2h4l1 2 2 1 2-.2 2 3.6-1.4 1.7v2l1.4 1.8-2 3.5-2-.3-2 1-1 2h-4l-1-2-2-1-2 .3-2-3.5L4.4 13v-2L3 9.4l2-3.6L7 6ZM15.4 12a3.4 3.4 0 1 1-6.8 0 3.4 3.4 0 1 1 6.8 0Z"
        }
        "play" => "M6 4v16l14-8Z",
        "pause" => "M8 5v14M16 5v14",
        "stop" => "M5 5h14v14H5z",
        "plus" => "M5 12h14M12 5v14",
        "x" => "m6 6 12 12M18 6 6 18",
        "check" => "m4 12 5 5L20 6",
        "search" => "M18 10.5a7.5 7.5 0 1 1-15 0 7.5 7.5 0 1 1 15 0Zm-2.2 5.3L21 21",
        "arrow" => "M4 12h16m-6-6 6 6-6 6",
        "next" => "m9 5 7 7-7 7",
        "back" => "m15 5-7 7 7 7",
        "first" => "M11 5 4 12l7 7M20 5l-7 7 7 7",
        "last" => "M4 5l7 7-7 7M13 5l7 7-7 7",
        "edit" => "m4 16 12-12a2 2 0 0 1 3 0l1 1a2 2 0 0 1 0 3L8 20l-5 1ZM14 6l4 4M13 20h8",
        "time" => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 7v5l3 2",
        "verify" => "M12 2 4 5v6q0 7 8 11 8-4 8-11V5ZM8.5 11.7l2.5 2.5 5-5",
        "preview" => "M2 12q10-15 20 0-10 15-20 0ZM15 12a3 3 0 1 1-6 0 3 3 0 1 1 6 0Z",
        "history" => "M4 5v5h5M4 10a8.5 8.5 0 1 1 1.6 8.5M12 7v5l3 2",
        "import" => "M12 3v12m-5-5 5 5 5-5M4 16v4h16v-4",
        "export" => "M12 16V4m-5 5 5-5 5 5M4 15v5h16v-5",
        "bin" => "M4 6h16M9 6V3h6v3M6 6l1 15h10l1-15M10 10v7m4-7v7",
        "warning" => "M12 3 2 20h20ZM12 9v4m0 3v.5",
        "filter" => "M3 5h18l-7 8v6l-4 2v-8Z",
        "sliders" => {
            "M3 7h4m5 0h9M3 17h10m5 0h3M12 7a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0ZM18 17a2.5 2.5 0 1 1-5 0 2.5 2.5 0 0 1 5 0Z"
        }
        "code" => "m7 6-5 6 5 6m10-12 5 6-5 6M14 4l-4 16",
        "bolt" => "M14 2 4 14h7l-1 8 10-12h-7Z",
        "refresh" => "M20 5v5h-5m5 0a8.5 8.5 0 0 0-16-2M4 19v-5h5m-5 0a8.5 8.5 0 0 0 16 2",
        "archive" => "M3 4h18v5H3zM5 9v11h14V9M10 13h4",
        "file" => "M5 3h9l5 5v13H5ZM14 3v6h5M9 13h6M9 17h4",
        "quit" => "M12 2v10M6 5a9 9 0 1 0 12 0",
        "mail" => "M3 5h18v14H3zM3 6l9 7 9-7",
        _ => "M21 12a9 9 0 1 1-18 0 9 9 0 1 1 18 0ZM12 11v5m0-9v.5",
    };
    rsx! {
        svg {
            width: "{size}",
            height: "{size}",
            view_box: "0 0 24 24",
            fill: "none",
            stroke: "currentColor",
            stroke_width: if name == "pause" { "2.7" } else { "1.8" },
            stroke_linecap: "round",
            stroke_linejoin: "round",
            "aria-hidden": "true",
            path { d }
        }
    }
}

#[component]
pub fn Mark() -> Element {
    rsx! {
        svg {
            width: "35",
            height: "35",
            view_box: "0 0 32 32",
            fill: "none",
            "aria-hidden": "true",
            path { d: "M2 20 15 1v19ZM2 22h28l-5 6H7Z", fill: "#f3ffff" }
            path { d: "M17 5 30 20H17Z", fill: "#57dec6" }
        }
    }
}

#[component]
pub fn Illustration() -> Element {
    // A fixed, bundled SVG. Never insert file names or external markup here.
    rsx! {
        div {
            class: "illustration",
            "aria-hidden": "true",
            dangerous_inner_html: include_str!("backup.svg"),
        }
        // A fixed, bundled SVG. Never insert file names or external markup here.
    }
}

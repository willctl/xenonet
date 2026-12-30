pub fn icon(name: &str) -> String {
    let path = match name {
        "orbit" => r#"<g fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round"><path d="m12 2 8 5v10l-8 5-8-5V7zM4 7l8 5 8-5m-8 5v10M8 5l8 5v4"/></g>"#,
        "fork" => {
            r#"<g fill="none" stroke="currentColor" stroke-width="1.7"><path d="M6 7v10m12-10v1q0 4-5 4t-7 3"/><circle cx="6" cy="5" r="2.4"/><circle cx="18" cy="5" r="2.4"/><circle cx="6" cy="19" r="2.4"/></g>"#
        }
        "record" => r#"<path d="M4 3h12l4 4v14H4zM8 3v6h7V3M8 21v-7h8v7" fill="none" stroke="currentColor" stroke-width="1.65" stroke-linejoin="round"/>"#,
        "open" => r#"<path d="m9 5 7 7-7 7" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round"/>"#,
        "access" => {
            r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" d="M12 2 21 6v6l-3 6-6 4-6-4-3-6V6zM9 11l3-3 3 3-3 3zM12 14v3"/>"#
        }
        "console" => r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linecap="round" stroke-linejoin="round" d="M2 5h16l4 4v11H2zM6 10l3 3-3 3m6 0h5"/>"#,
        "pair-key" => {
            r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" d="M2 9l4-5h6l4 5-4 5H6zM14 12l8 8m-5-5 2-2m0 4 2-2"/><circle cx="8.5" cy="9" r="1.6"/>"#
        }
        "timer" => {
            r#"<path fill="none" stroke="currentColor" stroke-width="1.65" stroke-linecap="round" stroke-linejoin="round" d="M9 2h6m-3 0v3m0 4v4l4 2m3-8 2-2"/><circle cx="12" cy="13" r="8" fill="none" stroke="currentColor" stroke-width="1.65"/>"#
        }
        "filing" => {
            r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" d="m3 7 9-5 9 5-9 5zM3 12l9 5 9-5M3 17l9 5 9-5M9 7h6"/>"#
        }
        "answers" => {
            r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" d="M5 3h14l3 3v9l-3 3h-6l-6 4v-4H5l-3-3V6zM7 9h10M7 13h6"/>"#
        }
        "account" => {
            r#"<path fill="none" stroke="currentColor" stroke-width="1.6" stroke-linejoin="round" stroke-linecap="round" d="M12 2 21 7v10l-9 5-9-5V7zM7 18v-2l3-2h4l3 2v2"/><circle cx="12" cy="9" r="2.8" fill="none" stroke="currentColor" stroke-width="1.6"/>"#
        }
        "pulse" => r#"<path d="M2 12h5l3-8 4 16 3-8h5" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round"/>"#,
        "pages" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 7L12 2L21 7L12 12Z M3 12L12 17L21 12 M3 17L12 22L21 17" />"##
        }
        "inbox" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 13L6 5H9 M15 5H18L21 13V20H3V13H8L10 16H14L16 13H21 M12 2V11 M9 8L12 11L15 8" />"##
        }
        "settings" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 6H6 M12 6H21 M3 18H12 M18 18H21 M6 6L9 3L12 6L9 9Z M12 18L15 15L18 18L15 21Z M3 12H21" />"##
        }
        "search" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 8L8 3H14L18 7V13L13 18H7L3 14Z M15.5 15.5L21.5 21.5 M7 10L10 7H12" />"##
        }
        "back" => r##"<path d="M10.3 5.3 4.6 11a1.4 1.4 0 0 0 0 2l5.7 5.7 1.06-1.06-4.9-4.9H20v-1.5H6.46l4.9-4.9L10.3 5.3Z" />"##,
        "close" => r##"<path d="m6.06 5 5.94 5.94L17.94 5 19 6.06 13.06 12 19 17.94 17.94 19 12 13.06 6.06 19 5 17.94 10.94 12 5 6.06 6.06 5Z" />"##,
        "copy" => r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M8 8H17L21 12V21H8Z M4 16H3V3H16V4" />"##,
        "pause" => r##"<path d="M7 4.5h3.5v15H7v-15Zm6.5 0H17v15h-3.5v-15Z" />"##,
        "play" => r##"<path d="M7 4.2c0-.8.86-1.28 1.53-.86l11.1 7.03c.63.4.63 1.32 0 1.72L8.53 19.12A1 1 0 0 1 7 18.27V4.2Z" />"##,
        "page" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M4 3H15L20 8V21H4Z M14 3V9H20 M8 13H16 M8 17H13" />"##
        }
        "note" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 4H17L21 8V17H12L7 21V17H3Z M7 9H14 M7 13H17" />"##
        }
        "log" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 13H7L10 5L14 19L17 11H22 M3 9V4H8 M16 20H21V15" />"##
        }
        "link" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M10 7L14 3H19L21 5V10L17 14 M14 17L10 21H5L3 19V14L7 10 M8 16L16 8" />"##
        }
        "edit" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M4 15L16 3L21 8L9 20L3 21Z M13 6L18 11 M4 15L9 20" />"##
        }
        "check" => r##"<path d="m9.5 16.4-4.2-4.2-1.06 1.06 5.26 5.26L20.76 7.26 19.7 6.2 9.5 16.4Z" />"##,
        "spark" => {
            r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 14L6 7L12 3L10 10L14 12L21 9L18 17L11 21Z M3 14L11 16L18 13 M11 16V21 M15 3L20 5L16 8Z" />"##
        }
        "send" => r##"<path fill="none" stroke="currentColor" stroke-width="1.8" stroke-linejoin="round" stroke-linecap="round" d="M3 11L21 3L13 21L10 14Z M10 14L21 3" />"##,
        "stop" => r##"<path d="M8 6.5h8A1.5 1.5 0 0 1 17.5 8v8a1.5 1.5 0 0 1-1.5 1.5H8A1.5 1.5 0 0 1 6.5 16V8A1.5 1.5 0 0 1 8 6.5Z" />"##,
        "retry" => r##"<path d="M12 4.5a7.5 7.5 0 0 1 6.9 4.55V5.5h1.5V11.5h-6V10h3.6A6 6 0 1 0 18 12h1.5A7.5 7.5 0 1 1 12 4.5Z" />"##,
        "chevron" => r##"<path d="m7.06 9 4.94 4.94L16.94 9 18 10.06l-6 6-6-6L7.06 9Z" />"##,
        _ => "",
    };
    format!(r#"<svg class="icon" width="16" height="16" viewBox="0 0 24 24" aria-hidden="true" fill="currentColor">{path}</svg>"#)
}

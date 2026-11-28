//! Page metadata shared by navigation, settings and the tray.

pub struct PageDef {
    pub key: &'static str,
    pub label: &'static str,
    pub glyph: char,
    /// Content height; navigation and margins add another 66 pixels.
    pub expanded_height: f32,
}

pub static PAGES: &[PageDef] = &[
    PageDef {
        key: "home",
        label: "主页",
        glyph: '\u{e80f}',
        expanded_height: 240.0,
    },
    PageDef {
        key: "msg",
        label: "消息",
        glyph: '\u{e8bd}',
        expanded_height: 430.0,
    },
    PageDef {
        key: "stock",
        label: "股票",
        glyph: '\u{eafc}',
        expanded_height: 330.0,
    },
    PageDef {
        key: "weather",
        label: "天气",
        glyph: '\u{e753}',
        expanded_height: 318.0,
    },
    PageDef {
        key: "ctl",
        label: "控制",
        glyph: '\u{e9e9}',
        expanded_height: 180.0,
    },
    PageDef {
        key: "clip",
        label: "剪贴板",
        glyph: '\u{e77f}',
        expanded_height: 400.0,
    },
    PageDef {
        key: "trans",
        label: "翻译",
        glyph: '\u{f2b7}',
        expanded_height: 400.0,
    },
    PageDef {
        key: "usage",
        label: "用量",
        glyph: '\u{e9d9}',
        expanded_height: 430.0,
    },
    PageDef {
        key: "settings",
        label: "设置",
        glyph: '\u{e713}',
        expanded_height: 330.0,
    },
];

use gpui::{Image, ImageFormat, Img, img, prelude::*, px};
use std::{
    collections::BTreeMap,
    sync::{Arc, LazyLock},
};

static ICONS: LazyLock<BTreeMap<&'static str, Arc<Image>>> = LazyLock::new(|| {
    [
        (
            "go",
            include_bytes!("../assets/file-icons/go.svg").as_slice(),
        ),
        (
            "rust",
            include_bytes!("../assets/file-icons/rust.svg").as_slice(),
        ),
        (
            "ts",
            include_bytes!("../assets/file-icons/ts.svg").as_slice(),
        ),
        (
            "react",
            include_bytes!("../assets/file-icons/react.svg").as_slice(),
        ),
        (
            "js",
            include_bytes!("../assets/file-icons/js.svg").as_slice(),
        ),
        (
            "markdown",
            include_bytes!("../assets/file-icons/markdown.svg").as_slice(),
        ),
        (
            "json",
            include_bytes!("../assets/file-icons/brackets-yellow.svg").as_slice(),
        ),
        (
            "proto",
            include_bytes!("../assets/file-icons/proto.svg").as_slice(),
        ),
        (
            "document",
            include_bytes!("../assets/file-icons/document.svg").as_slice(),
        ),
    ]
    .into_iter()
    .map(|(name, bytes)| {
        (
            name,
            Arc::new(Image::from_bytes(ImageFormat::Svg, bytes.to_vec())),
        )
    })
    .collect()
});

pub fn file_icon(path: &str) -> Img {
    let name = match path.rsplit('.').next().unwrap_or("") {
        "go" => "go",
        "rs" => "rust",
        "ts" | "mts" | "cts" => "ts",
        "tsx" | "jsx" => "react",
        "js" | "mjs" | "cjs" => "js",
        "md" => "markdown",
        "json" | "jsonc" => "json",
        "proto" => "proto",
        _ => "document",
    };
    img(ICONS[name].clone()).size(px(14.)).flex_shrink_0()
}

use axum::{Router, http::header, response::Html, routing::get};

pub fn routes() -> Router<super::Server> {
    let mut app = Router::new().route("/", get(index));
    for (path, mime, bytes) in [
        (
            "/app.js",
            "text/javascript",
            &include_bytes!("../web/app.js")[..],
        ),
        (
            "/inspector.js",
            "text/javascript",
            include_bytes!("../web/inspector.js"),
        ),
        ("/style.css", "text/css", include_bytes!("../web/style.css")),
        (
            "/mark.svg",
            "image/svg+xml",
            include_bytes!("../web/mark.svg"),
        ),
        (
            "/ridge.svg",
            "image/svg+xml",
            include_bytes!("../web/ridge.svg"),
        ),
        (
            "/dm-sans.woff2",
            "font/woff2",
            include_bytes!("../web/dm-sans.woff2"),
        ),
    ] {
        app = app.route(
            path,
            get(move || async move { ([(header::CONTENT_TYPE, mime)], bytes) }),
        );
    }
    app
}

async fn index() -> impl axum::response::IntoResponse {
    (
        [(
            header::CONTENT_SECURITY_POLICY,
            "default-src 'self'; object-src 'none'; base-uri 'none'",
        )],
        Html(include_str!("../web/index.html")),
    )
}

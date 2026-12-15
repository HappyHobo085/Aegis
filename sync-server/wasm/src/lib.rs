mod auth;
mod caps;
mod devices;
mod http;
mod keys;
mod records;
mod retention;
mod store;

wit_bindgen::generate!({
    inline: "package aegis:sync; world kv { import meshnode:kv/store; import meshnode:kv/local; }",
    path: "wit",
    generate_all,
});

#[wstd::http_server]
async fn main(
    req: wstd::http::Request<wstd::http::Body>,
) -> Result<wstd::http::Response<wstd::http::Body>, wstd::http::Error> {
    Ok(http::serve(req).await)
}

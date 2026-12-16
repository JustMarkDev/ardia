use ardia_engine::Services;
use serde_json::{Value, json};

use super::kit::{bad, engine_failed, engine_target, later, or_done};
use super::schema;
use super::table::{Done, SocketMethod, method};
use crate::coordinator::AppCoordinator;

const ICON_SIZE: u32 = 32;

fn page_of(value: Option<&Value>) -> Option<String> {
    let text = value.and_then(Value::as_str)?;
    let url = url::Url::parse(text).ok()?;
    matches!(url.scheme(), "http" | "https").then(|| crate::page_icons::page_key(text).to_owned())
}

fn get(c: &AppCoordinator, _: u64, p: Value, done: Done) {
    let Some(url) = page_of(p.get("url")) else {
        return done(Err(bad(format!(
            "{} isn't a web address like https://example.com/.",
            super::kit::shown(p.get("url"))
        ))));
    };
    let t = or_done!(engine_target(c, &p), done);
    let reply = Services::new(t.engine.as_ref(), &t.dir).call(
        "ac_favicons_get",
        json!({ "pages": [&url], "icons": [], "size": ICON_SIZE }),
    );
    let profile = t.profile;
    later(c, done, async move {
        let answer = reply.await.map_err(engine_failed)?;
        let png = answer
            .get("pages")
            .and_then(|pages| pages.get(&url))
            .and_then(|found| found.get("png"))
            .and_then(Value::as_str)
            .filter(|png| !png.is_empty());
        Ok(match png {
            Some(png) => {
                json!({ "url": url, "profile": profile, "found": true, "mime": "image/png", "data": png })
            }
            None => {
                json!({ "url": url, "profile": profile, "found": false, "mime": null, "data": null })
            }
        })
    });
}

pub const METHODS: &[SocketMethod] = &[method! {
    "favicons.get", false, Later(get), "{url, profile, found, mime, data}",
    "A page's icon as Ardia keeps it: the image as base64, from the app's cache or the profile's icon database",
    schema::obj(json!({
        "url": schema::text("A page address like https://example.com/"),
        "profile": schema::profile()
    }), &["url"])
}];

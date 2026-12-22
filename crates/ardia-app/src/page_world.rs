use std::time::Duration;

use ardia_engine::{BrowserEngine, EngineTabId};
use serde_json::{Value, json};

#[derive(Clone, Copy)]
pub(crate) struct PageWorld {
    pub name: &'static str,
    pub deadline: Duration,
}

async fn open_world(
    engine: &dyn BrowserEngine,
    engine_tab: EngineTabId,
    world: PageWorld,
) -> Option<i64> {
    let tree = engine
        .devtools_call(
            engine_tab,
            "Page.getFrameTree",
            Some(json!({})),
            world.deadline,
        )
        .await
        .ok()?;
    let frame = tree.pointer("/frameTree/frame/id")?.as_str()?.to_owned();
    let opened = engine
        .devtools_call(
            engine_tab,
            "Page.createIsolatedWorld",
            Some(
                json!({ "frameId": frame, "worldName": world.name, "grantUniveralAccess": false }),
            ),
            world.deadline,
        )
        .await
        .ok()?;
    opened.get("executionContextId")?.as_i64()
}

pub(crate) async fn evaluate_in_world(
    engine: &dyn BrowserEngine,
    engine_tab: EngineTabId,
    mut context: Option<i64>,
    world: PageWorld,
    code: &str,
) -> (Option<Value>, Option<i64>) {
    for _ in 0..2 {
        let id = match context.take() {
            Some(id) => id,
            None => match open_world(engine, engine_tab, world).await {
                Some(id) => id,
                None => return (None, None),
            },
        };
        let answer = engine
            .devtools_call(
                engine_tab,
                "Runtime.evaluate",
                Some(json!({ "expression": code, "contextId": id, "returnByValue": true })),
                world.deadline,
            )
            .await;
        match answer {
            Ok(answer) if answer.get("exceptionDetails").is_none() => {
                return (answer.pointer("/result/value").cloned(), Some(id));
            }
            Ok(_) => return (None, Some(id)),
            Err(_) => {}
        }
    }
    (None, None)
}

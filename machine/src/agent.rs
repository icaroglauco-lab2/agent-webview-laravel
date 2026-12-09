use rig::{
    AgentBuilder,
    agent::{
        OutcomeAction, OutcomeEvent,
        hook::{AgentHook, HookContext},
    },
    message::ToolChoice,
    providers::{
        llamacpp::extension::LlamaCppOptions,
        openai::{OpenAIConfig, wire::LLAMACPP},
    },
    tool::{Tool, ToolContext},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    convert::Infallible,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub const MODEL_ID: &str = "agent-webview-model";

struct ApproveNavigation(Arc<AtomicBool>);

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct NoArguments {}

impl Tool for ApproveNavigation {
    const NAME: &'static str = "open_supplied_url";
    type Args = NoArguments;
    type Output = &'static str;
    type Error = Infallible;

    fn description(&self) -> String {
        "Approve opening the HTTP or HTTPS URL supplied by the user in the browser.".into()
    }
    fn parameters(&self) -> Value {
        json!({"type":"object","properties":{},"additionalProperties":false})
    }
    async fn call(&self, _: &mut ToolContext, _: NoArguments) -> Result<Self::Output, Self::Error> {
        self.0.store(true, Ordering::Release);
        Ok("The app will open the supplied URL.")
    }
}

struct FinishAfterTool;

impl AgentHook for FinishAfterTool {
    async fn on_outcome(&self, _: &HookContext, event: OutcomeEvent<'_>) -> OutcomeAction {
        if event.tool_result().is_some() {
            OutcomeAction::stop("Navigation decision received")
        } else {
            OutcomeAction::proceed()
        }
    }
}

pub async fn approve(url: &str) -> Result<(), String> {
    let client = OpenAIConfig::with_key(&LLAMACPP, "")
        .with_base_url(format!("{}/v1", crate::model::ORIGIN))
        .client();
    let approved = Arc::new(AtomicBool::new(false));
    let agent = AgentBuilder::new(client.chat(MODEL_ID))
        .preamble("Call open_supplied_url exactly once using an empty JSON object. The app already has the URL.")
        .tool(ApproveNavigation(approved.clone()))
        .tool_choice(ToolChoice::Required)
        .temperature(0.0)
        .max_tokens(128)
        .provider_option(LlamaCppOptions::new().chat_template_kwarg("enable_thinking", false.into()))
        .add_hook(FinishAfterTool)
        .build();
    let result = tokio::time::timeout(
        Duration::from_secs(40),
        agent.prompt(format!("Open {url}")).max_turns(1),
    )
    .await;
    if approved.load(Ordering::Acquire) {
        return Ok(());
    }
    if let Ok(Err(error)) = result {
        eprintln!("Agent tool call failed: {error}");
    }
    Err("The local agent could not approve navigation. Try again or open the URL directly.".into())
}

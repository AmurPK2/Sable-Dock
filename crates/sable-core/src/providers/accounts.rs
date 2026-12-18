//! Display names only. There is no login, credential reader or CLI launcher.
pub struct AiProvider { pub id: &'static str, pub name: &'static str }
pub const AI_PROVIDERS: &[AiProvider] = &[
    AiProvider { id: "claude", name: "Claude" },
    AiProvider { id: "chatgpt", name: "ChatGPT" },
    AiProvider { id: "gemini", name: "Gemini" },
    AiProvider { id: "antigravity", name: "Antigravity" },
    AiProvider { id: "grok", name: "Grok" },
    AiProvider { id: "deepseek", name: "DeepSeek" },
    AiProvider { id: "glm", name: "GLM" },
];
pub fn ai(id: &str) -> Option<&'static AiProvider> {
    AI_PROVIDERS.iter().find(|p| p.id == id)
}

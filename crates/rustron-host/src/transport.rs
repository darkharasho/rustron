//! Decision D3: the IPC transport without engine patches. Renderer to main: console lines with a
//! per-window nonce. Main to renderer: `evaluate_javascript`. Behind a trait so another engine
//! (CEF) can use its own primitives.

use rustron_electron::{deliver_script, renderer_user_script, transport_text, RendererConfig};

/// What a console line from a page is, to the host.
#[derive(Debug, PartialEq, Eq)]
pub enum Inbound {
    /// A codec message for main-process JS.
    Ipc(String),
    /// The runtime exists: sends to the page may go now.
    Hello,
    /// `drag` and `toggleMaximize` (frameless windows), for the host.
    Drag,
    ToggleMaximize,
    /// Carried the IPC prefix with the wrong nonce: dropped, never shown.
    Forged,
    /// An ordinary console line.
    Console,
}

pub trait Transport {
    fn user_script(&self, cfg: &RendererConfig) -> String;
    fn parse_console(&self, nonce: &str, message: &str) -> Inbound;
    /// One script that hands every text, in order, to the page.
    fn deliver_script(&self, nonce: &str, texts: &[String]) -> String;
}

pub struct ConsoleTransport;

impl Transport for ConsoleTransport {
    fn user_script(&self, cfg: &RendererConfig) -> String {
        renderer_user_script(cfg)
    }

    fn parse_console(&self, nonce: &str, message: &str) -> Inbound {
        match transport_text(message, nonce) {
            Some("hello") => Inbound::Hello,
            Some("drag") => Inbound::Drag,
            Some("toggleMaximize") => Inbound::ToggleMaximize,
            Some(text) => Inbound::Ipc(text.to_owned()),
            None if message.starts_with("\u{1}rustron:") => Inbound::Forged,
            None => Inbound::Console,
        }
    }

    fn deliver_script(&self, nonce: &str, texts: &[String]) -> String {
        // A throwing listener must not stop the rest of the batch.
        let mut out = String::new();
        for text in texts {
            out.push_str("try{");
            out.push_str(&deliver_script(nonce, text));
            out.push_str("}catch(e){}\n");
        }
        out
    }
}

/// 32 random hex characters.
pub fn new_nonce() -> String {
    use rand::RngCore;
    let mut bytes = [0u8; 16];
    rand::rngs::OsRng.fill_bytes(&mut bytes);
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}


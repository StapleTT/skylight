//! The host's clipboard, by means of wl-clipboard. Text only.
use anyhow::{Context, Result, bail, ensure};
use std::process::Stdio;
use std::time::Duration;
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::Command;
use tokio::sync::mpsc::UnboundedSender;

/// Bytes of the longest text that is passed on.
pub const LONGEST: u64 = 1 << 20;

/// Send what is copied from now on, or None for what is no text, too long, or marked as secret by a password manager.
/// Ends only with an error.
pub async fn follow(copied: &UnboundedSender<Option<String>>) -> Result<()> {
    let mut watcher = crate::helper(&["wl-paste", "--watch", "sh", "-c", "echo $CLIPBOARD_STATE"])
        .spawn()
        .context("cannot start wl-paste")?;
    let mut changes = BufReader::new(watcher.stdout.take().unwrap()).lines();
    changes.next_line().await?; // what is there already
    while let Some(state) = changes.next_line().await? {
        match state.as_str() {
            "data" => copied.send(read().await?)?,
            "sensitive" => copied.send(None)?,
            _ => {} // programs clear it before they set it
        }
    }
    bail!("wl-paste ended")
}

async fn read() -> Result<Option<String>> {
    let mut paste = crate::helper(&["wl-paste", "--no-newline", "--type", "text/plain"]).spawn()?;
    let mut text = vec![];
    let mut output = paste.stdout.take().unwrap().take(LONGEST + 1);
    // The app that has the text may not answer.
    let done = tokio::time::timeout(Duration::from_secs(2), output.read_to_end(&mut text)).await;
    Ok(match (done, String::from_utf8(text)) {
        (Ok(Ok(length)), Ok(text)) if length > 0 && length as u64 <= LONGEST => Some(text),
        _ => None,
    })
}

/// Returns when apps can paste it.
pub async fn copy(text: &str) -> Result<()> {
    let mut copy = Command::new("wl-copy")
        .args(["--type", "text/plain"])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .process_group(0) // it stays to hand out the text, and Ctrl+C is not meant for it
        .spawn()
        .context("cannot start wl-copy")?;
    let mut input = copy.stdin.take().unwrap();
    let done = async {
        input.write_all(text.as_bytes()).await?;
        drop(input);
        copy.wait().await
    };
    let status = tokio::time::timeout(Duration::from_secs(2), done).await.context("wl-copy hangs")??;
    ensure!(status.success(), "wl-copy failed");
    Ok(())
}

/// Text as a single line.
pub fn escape(text: &str) -> String {
    text.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r")
}

pub fn unescape(line: &str) -> String {
    let mut text = String::with_capacity(line.len());
    let mut characters = line.chars();
    while let Some(c) = characters.next() {
        text.push(match c {
            '\\' => match characters.next() {
                Some('n') => '\n',
                Some('r') => '\r',
                other => other.unwrap_or('\\'),
            },
            c => c,
        });
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_and_back() {
        for text in ["", "plain", "two\nlines\r\n", r"C:\new\\path\", "\\\n\\n ü 🦊\t"] {
            assert!(!escape(text).contains(['\n', '\r']));
            assert_eq!(unescape(&escape(text)), text);
        }
        assert_eq!(unescape("\\"), "\\");
    }
}

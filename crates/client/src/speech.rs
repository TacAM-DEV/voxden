//! Reads short texts aloud with the voice of the system, for sound packs that are only texts.

use anyhow::Result;

use crate::lang::tr;

/// Names of others are in the texts, and they can be long.
const MAX_CHARS: usize = 200;

/// Who and what a sound is about, for the placeholders in the texts of a pack.
#[derive(Debug, Clone, Default)]
pub struct Words {
    pub client: String,
    pub channel: String,
    pub server: String,
}

impl Words {
    /// Puts them into `${clientname}` and so on; placeholders without a meaning here go.
    pub fn fill(&self, text: &str) -> String {
        let mut filled = String::new();
        let mut rest = text;
        while let Some((before, after)) = rest.split_once("${") {
            filled += before;
            let Some((name, after)) = after.split_once('}') else {
                rest = "";
                break;
            };
            filled += match name.to_lowercase().as_str() {
                "clientname" => &self.client,
                "channelname" => &self.channel,
                "servername" => &self.server,
                _ => "",
            };
            rest = after;
        }
        filled += rest;
        let words = filled.split(|c: char| c.is_whitespace() || c.is_control());
        let words: Vec<&str> = words.filter(|w| !w.is_empty()).collect();
        words.join(" ").chars().take(MAX_CHARS).collect()
    }
}

/// Whether there is a voice on this PC. Takes a moment.
#[cfg(windows)]
pub fn available() -> bool {
    use windows::Media::SpeechSynthesis::SpeechSynthesizer;
    SpeechSynthesizer::AllVoices().is_ok_and(|voices| voices.Size().is_ok_and(|n| n > 0))
}

/// The text as a WAV file, spoken by the voice chosen in Windows.
#[cfg(windows)]
pub fn speak(text: &str) -> Result<Vec<u8>> {
    use windows::{
        core::HSTRING, Media::SpeechSynthesis::SpeechSynthesizer, Storage::Streams::DataReader,
    };
    let voice = SpeechSynthesizer::new()?;
    // Plain text, not SSML: a nickname cannot change how it is read.
    let stream = voice
        .SynthesizeTextToStreamAsync(&HSTRING::from(text))?
        .get()?;
    let size = u32::try_from(stream.Size()?)?;
    let reader = DataReader::CreateDataReader(&stream.GetInputStreamAt(0)?)?;
    reader.LoadAsync(size)?.get()?;
    let mut data = vec![0; size as usize];
    reader.ReadBytes(&mut data)?;
    Ok(data)
}

/// Whether there is a program for it.
#[cfg(not(windows))]
pub fn available() -> bool {
    program().is_some()
}

#[cfg(not(windows))]
fn program() -> Option<std::path::PathBuf> {
    let path = std::env::var_os("PATH")?;
    let folders: Vec<_> = std::env::split_paths(&path).collect();
    let names = ["espeak-ng", "espeak"].into_iter();
    let mut programs = names.flat_map(|name| folders.iter().map(move |f| f.join(name)));
    programs.find(|p| p.is_file())
}

/// The text as a WAV file, spoken by eSpeak in the language of the system.
#[cfg(not(windows))]
pub fn speak(text: &str) -> Result<Vec<u8>> {
    use anyhow::{ensure, Context};
    use std::{
        io::Write,
        process::{Command, Stdio},
    };
    let program = program().context(tr("eSpeak is not installed"))?;
    let run = |language: Option<&str>| -> Result<Vec<u8>> {
        let mut command = Command::new(&program);
        command.args(["--stdin", "--stdout"]);
        if let Some(language) = language {
            command.args(["-v", language]);
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()?;
        // Not as an argument, or a nickname could be an option.
        let mut input = child.stdin.take().context("no input")?;
        input.write_all(text.as_bytes())?;
        drop(input);
        let output = child.wait_with_output()?;
        ensure!(output.status.success(), tr("eSpeak does not work"));
        Ok(output.stdout)
    };
    let set = |name: &&str| std::env::var(name).ok().filter(|v| !v.is_empty());
    let locale = ["LC_ALL", "LC_MESSAGES", "LANG"].iter().find_map(set);
    let language: String = locale
        .unwrap_or_default()
        .chars()
        .take_while(char::is_ascii_lowercase)
        .collect();
    match language.len() {
        2 | 3 => run(Some(&language)).or_else(|_| run(None)),
        _ => run(None),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_in_names() {
        let words = Words {
            client: "Ann\n${servername}".into(),
            channel: "Lobby".into(),
            server: "Night Owls".into(),
        };
        let fill = |text| words.fill(text);
        assert_eq!(
            fill("${clientname} in ${channelname}, ${ServerName}${other}"),
            "Ann ${servername} in Lobby, Night Owls"
        );
        assert_eq!(fill("no names"), "no names");
        assert_eq!(fill("broken ${clientname"), "broken");
        assert_eq!(fill(&"x".repeat(900)).len(), MAX_CHARS);
    }
}

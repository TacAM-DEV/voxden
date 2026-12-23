//! Reads the dump of a TeamSpeak 3 server that keeps its data in MariaDB or MySQL, as
//! `mariadb-dump` and `mysqldump` write it. The tables are the same as in the SQLite file.

use std::collections::HashMap;

use anyhow::{bail, ensure, Context, Result};
use rusqlite::{params_from_iter, types::Value, Connection};

const INCOMPLETE: &str = "the dump is not complete: make it again";

/// Whether this is a dump and not a SQLite file.
pub fn is_dump(data: &[u8]) -> bool {
    let start = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let start = start.trim_ascii_start();
    let words: [&[u8]; 6] = [b"-- ", b"/*", b"CREATE ", b"INSERT ", b"DROP ", b"SET "];
    is_utf16(data) || words.iter().any(|w| start.starts_with(w))
}

/// PowerShell writes the output of a program like this.
fn is_utf16(data: &[u8]) -> bool {
    data.starts_with(b"\xff\xfe")
}

/// Puts the wanted tables of a dump into a database in memory. Their columns get no types
/// and no rules: real servers have rows that break those of TeamSpeak's SQLite tables.
pub fn read(data: &[u8], wanted: &[&str]) -> Result<Connection> {
    ensure!(
        !is_utf16(data),
        "PowerShell changed the characters of this dump. Make it with --result-file=ts3.sql \
         instead of > ts3.sql"
    );
    let data = data.strip_prefix(b"\xef\xbb\xbf").unwrap_or(data);
    let says_its_end = data.starts_with(b"-- MariaDB dump")
        || data.starts_with(b"-- MySQL dump")
        || data.starts_with(b"/*M!");
    let end = &data[data.len().saturating_sub(200)..];
    let marker = b"-- Dump completed";
    if says_its_end && !end.windows(marker.len()).any(|w| w == marker) {
        bail!(INCOMPLETE);
    }

    let mut db = Connection::open_in_memory()?;
    let tx = db.transaction()?;
    let mut tables: HashMap<String, Vec<String>> = HashMap::new();
    let mut tokens = Tokens { data, at: 0 };
    while let Some(first) = tokens.next()? {
        if first == Token::Sign(b';') {
            continue;
        }
        let (creates, inserts) = (first.is("CREATE"), first.is("INSERT"));
        if !creates && !inserts {
            tokens.skip_statement()?;
            continue;
        }
        // CREATE TABLE IF NOT EXISTS `name`, INSERT IGNORE INTO `name`
        let mut is_table = inserts;
        let name = loop {
            match tokens.need()? {
                Token::Name(name) => break Some(name),
                Token::Word(w) => {
                    let known = ["TABLE", "IF", "NOT", "EXISTS", "INTO", "IGNORE"];
                    is_table |= w.eq_ignore_ascii_case(b"TABLE");
                    if !known.iter().any(|k| w.eq_ignore_ascii_case(k.as_bytes())) {
                        break Some(lossy(w));
                    }
                }
                Token::Sign(b';') => break None,
                _ => {
                    tokens.skip_statement()?;
                    break None;
                }
            }
        };
        let Some(name) = name else { continue };
        if !is_table || !wanted.contains(&name.as_str()) {
            tokens.skip_statement()?;
            continue;
        }
        if creates {
            let columns = tokens.columns()?;
            tokens.skip_statement()?;
            ensure!(
                !tables.contains_key(&name),
                "the dump has two tables \"{name}\": make it of TeamSpeak's database only"
            );
            create(&tx, &name, &columns)?;
            tables.insert(name, columns);
            continue;
        }

        let mut columns = None;
        loop {
            match tokens.need()? {
                Token::Sign(b'(') => columns = Some(tokens.names()?),
                t if t.is("VALUES") => break,
                _ => bail!("cannot read the rows of the table \"{name}\" in the dump"),
            }
        }
        let columns = match (columns, tables.get(&name)) {
            (Some(columns), known) => {
                if known.is_none() {
                    create(&tx, &name, &columns)?;
                    tables.insert(name.clone(), columns.clone());
                }
                columns
            }
            (None, Some(known)) => known.clone(),
            (None, None) => bail!("the dump does not tell the columns of the table \"{name}\""),
        };
        let marks = vec!["?"; columns.len()].join(", ");
        let sql = format!(
            "INSERT INTO {} ({}) VALUES ({marks})",
            quoted(&name),
            list(&columns)
        );
        let mut insert = tx.prepare_cached(&sql)?;
        loop {
            match tokens.need()? {
                Token::Sign(b'(') => {
                    let row = tokens.row()?;
                    ensure!(
                        row.len() == columns.len(),
                        "a row of the table \"{name}\" in the dump does not fit its columns"
                    );
                    insert.execute(params_from_iter(row))?;
                }
                Token::Sign(b',') => {}
                Token::Sign(b';') => break,
                _ => bail!("cannot read the rows of the table \"{name}\" in the dump"),
            }
        }
    }
    tx.commit()?;
    Ok(db)
}

fn create(db: &Connection, name: &str, columns: &[String]) -> Result<()> {
    let sql = format!("CREATE TABLE {} ({})", quoted(name), list(columns));
    db.execute_batch(&sql)
        .with_context(|| format!("cannot read the table \"{name}\" in the dump"))
}

fn quoted(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn list(names: &[String]) -> String {
    let names: Vec<String> = names.iter().map(|n| quoted(n)).collect();
    names.join(", ")
}

fn lossy(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

#[derive(Debug, PartialEq)]
enum Token<'a> {
    /// In backticks, or in double quotes as in ANSI mode.
    Name(String),
    Text(String),
    /// Key words and numbers.
    Word(&'a [u8]),
    Sign(u8),
}

impl Token<'_> {
    fn is(&self, word: &str) -> bool {
        matches!(self, Token::Word(w) if w.eq_ignore_ascii_case(word.as_bytes()))
    }
}

struct Tokens<'a> {
    data: &'a [u8],
    at: usize,
}

impl<'a> Tokens<'a> {
    /// `None` at the end of the dump. Leaves out comments, also those that MySQL runs:
    /// nothing in them is needed.
    fn next(&mut self) -> Result<Option<Token<'a>>> {
        loop {
            let rest = &self.data[self.at..];
            let Some(&first) = rest.first() else {
                return Ok(None);
            };
            let length = if first.is_ascii_whitespace() {
                1
            } else if first == b'#' || is_line_comment(rest) {
                let end = rest.iter().position(|b| *b == b'\n');
                end.map_or(rest.len(), |i| i + 1)
            } else if rest.starts_with(b"/*") {
                let end = rest[2..].windows(2).position(|w| w == b"*/");
                end.context(INCOMPLETE)? + 4
            } else {
                break;
            };
            self.at += length;
        }
        let start = self.at;
        let first = self.data[start];
        let is_word = |b: &u8| b.is_ascii_alphanumeric() || b"_.+-$@".contains(b);
        Ok(Some(match first {
            b'\'' => Token::Text(self.quoted()?),
            b'`' | b'"' => Token::Name(self.quoted()?),
            _ if is_word(&first) => {
                let rest = &self.data[start..];
                let end = rest.iter().position(|b| !is_word(b));
                let word = &rest[..end.unwrap_or(rest.len())];
                self.at += word.len();
                Token::Word(word)
            }
            _ => {
                self.at += 1;
                Token::Sign(first)
            }
        }))
    }

    fn need(&mut self) -> Result<Token<'a>> {
        self.next()?.context(INCOMPLETE)
    }

    /// From its first quote to behind the last one.
    fn quoted(&mut self) -> Result<String> {
        let quote = self.data[self.at];
        self.at += 1;
        let mut out = Vec::new();
        loop {
            let byte = self.byte()?;
            if byte == quote {
                if self.data.get(self.at) != Some(&quote) {
                    return Ok(lossy(&out));
                }
                self.at += 1;
                out.push(quote);
            } else if byte == b'\\' && quote == b'\'' {
                out.push(match self.byte()? {
                    b'0' => 0,
                    b'n' => b'\n',
                    b'r' => b'\r',
                    b't' => b'\t',
                    b'b' => 8,
                    b'Z' => 26,
                    other => other,
                });
            } else {
                out.push(byte);
            }
        }
    }

    fn byte(&mut self) -> Result<u8> {
        let byte = self.data.get(self.at).context(INCOMPLETE)?;
        self.at += 1;
        Ok(*byte)
    }

    fn skip_statement(&mut self) -> Result<()> {
        while self.need()? != Token::Sign(b';') {}
        Ok(())
    }

    /// The columns of a CREATE TABLE, without its keys.
    fn columns(&mut self) -> Result<Vec<String>> {
        ensure!(
            self.need()? == Token::Sign(b'('),
            "cannot read a table in the dump"
        );
        let (mut columns, mut depth, mut is_start) = (Vec::new(), 1, true);
        while depth > 0 {
            let token = self.need()?;
            let starts = std::mem::take(&mut is_start);
            match token {
                Token::Name(name) if starts => columns.push(name),
                Token::Sign(b'(') => depth += 1,
                Token::Sign(b')') => depth -= 1,
                Token::Sign(b',') => is_start = depth == 1,
                _ => {}
            }
        }
        Ok(columns)
    }

    /// Up to the closing bracket.
    fn names(&mut self) -> Result<Vec<String>> {
        let mut names = Vec::new();
        loop {
            match self.need()? {
                Token::Name(name) => names.push(name),
                Token::Word(name) => names.push(lossy(name)),
                Token::Sign(b',') => {}
                Token::Sign(b')') => return Ok(names),
                _ => bail!("cannot read the columns of a table in the dump"),
            }
        }
    }

    /// Up to the closing bracket.
    fn row(&mut self) -> Result<Vec<Value>> {
        let mut row = Vec::new();
        loop {
            match self.need()? {
                Token::Text(text) => row.push(Value::Text(text)),
                // _binary 'text', _utf8mb4 'text'
                Token::Word([b'_', ..]) | Token::Sign(b',') => {}
                Token::Word(word) => row.push(value(word)?),
                Token::Sign(b')') => return Ok(row),
                _ => bail!("cannot read a value in the dump"),
            }
        }
    }
}

fn is_line_comment(rest: &[u8]) -> bool {
    rest.starts_with(b"--") && rest.get(2).is_none_or(u8::is_ascii_whitespace)
}

fn value(word: &[u8]) -> Result<Value> {
    let text = std::str::from_utf8(word)?;
    if text.eq_ignore_ascii_case("NULL") {
        return Ok(Value::Null);
    }
    // Made with --hex-blob.
    if let Some(digits) = text.strip_prefix("0x") {
        let bytes: Option<Vec<u8>> = (digits.as_bytes().chunks(2))
            .map(|pair| u8::from_str_radix(std::str::from_utf8(pair).ok()?, 16).ok())
            .collect();
        return Ok(Value::Text(lossy(
            &bytes.context("cannot read a value in the dump")?,
        )));
    }
    if let Ok(number) = text.parse() {
        return Ok(Value::Integer(number));
    }
    let number = text.parse().context("cannot read a value in the dump")?;
    Ok(Value::Real(number))
}

#[cfg(test)]
mod tests {
    use super::*;

    const DUMP: &str = r"/*M!999999\- enable the sandbox mode */
-- MariaDB dump 10.19  Distrib 12.3.2-MariaDB
/*!40101 SET NAMES utf8mb4 */;
DROP TABLE IF EXISTS `clients`;
CREATE TABLE `clients` (
  `client_id` int(11) NOT NULL AUTO_INCREMENT,
  `nick` varchar(100) DEFAULT 'a,b',
  `login` varchar(20) DEFAULT NULL,
  `rate` decimal(5,2) DEFAULT 0.00,
  PRIMARY KEY (`client_id`),
  UNIQUE KEY `login` (`login`)
) ENGINE=InnoDB DEFAULT CHARSET=utf8mb4;
LOCK TABLES `clients` WRITE;
/*!40000 ALTER TABLE `clients` DISABLE KEYS */;
INSERT INTO `clients` VALUES
(1,'It\'s; (me), -- \\ 🍔','',-1.50),
(2,'two''s\nlines','',NULL);
INSERT INTO `clients` (`nick`, `client_id`) VALUES (_binary 'x',3),(0x4142,-4);
UNLOCK TABLES;
CREATE TABLE `other` (`a` int);
INSERT INTO `other` VALUES (1);
CREATE TABLE `bans` (`ban_id` int);
-- Dump completed on 2026-12-23 11:07:27
";

    #[test]
    fn a_dump_becomes_a_database() {
        assert!(is_dump(DUMP.as_bytes()));
        assert!(!is_dump(b"SQLite format 3\0"));
        let db = read(DUMP.as_bytes(), &["clients", "bans"]).unwrap();
        let mut query = db
            .prepare("SELECT client_id, nick, login FROM clients")
            .unwrap();
        let rows: Vec<(i64, String, Option<String>)> = query
            .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))
            .unwrap()
            .map(Result::unwrap)
            .collect();
        let row = |id, nick: &str, login: Option<&str>| (id, nick.into(), login.map(Into::into));
        assert_eq!(
            rows,
            [
                // Two empty login names: real servers have them although they are UNIQUE.
                row(1, "It's; (me), -- \\ 🍔", Some("")),
                row(2, "two's\nlines", Some("")),
                row(3, "x", None),
                row(-4, "AB", None),
            ]
        );
        let empty: i64 = db
            .query_row("SELECT count(*) FROM bans", [], |r| r.get(0))
            .unwrap();
        assert_eq!(empty, 0);
        assert!(db.prepare("SELECT * FROM other").is_err());
    }

    #[test]
    fn broken_dumps_are_refused() {
        let error = |text: &str| {
            let result = read(text.as_bytes(), &["clients", "bans"]);
            format!("{:#}", result.unwrap_err())
        };
        // Wherever it ends too early.
        for (end, _) in DUMP.char_indices().skip(60) {
            if end < DUMP.find("-- Dump completed").unwrap() {
                assert!(error(&DUMP[..end]).contains("not complete"), "{end}");
            }
        }
        assert!(error("INSERT INTO `bans` VALUES (1);").contains("columns"));
        assert!(error("INSERT INTO `bans` (`a`) VALUES (1,2);").contains("does not fit"));
        assert!(error("INSERT INTO `bans` (`a`) VALUES (1").contains("not complete"));
        let twice = "CREATE TABLE `bans` (`a` int);".repeat(2);
        assert!(error(&twice).contains("two tables"));
        let utf16 = b"\xff\xfe-\0-\0";
        assert!(is_dump(utf16));
        let refused = read(utf16, &[]).unwrap_err().to_string();
        assert!(refused.contains("--result-file"));
    }
}

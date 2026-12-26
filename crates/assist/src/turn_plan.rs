use centraid_domain::chat_dialect::SELECT_KW;

#[derive(Default)]
pub(crate) struct ReadSniffer {
    raw: String,
    settled: bool,
}

impl ReadSniffer {
    pub(crate) fn push(&mut self, token: &str) -> Option<&str> {
        if self.settled {
            return None;
        }
        self.raw.push_str(token);
        let statement = self.raw.trim_start();
        if !(statement.starts_with(SELECT_KW) || statement.starts_with('$')) {
            return None;
        }
        let (_, rest) = statement.split_once(" FROM ")?;
        let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_'))?;
        self.settled = true;
        Some(&rest[..end])
    }
}

use crate::escape::vault_text;
use crate::ground::GroundedTurn;
use crate::manifest::CatalogManifest;
use crate::state::SessionState;

pub const TOOLS_TOKEN_BUDGET: usize = 380;
pub const CONTEXT_TOKEN_BUDGET: usize = 260;

impl GroundedTurn {
    #[must_use]
    pub fn render_dynamic_prompt(&self) -> String {
        self.render_dynamic_prompt_inner(None, None, false)
    }

    #[must_use]
    pub fn render_for_input(
        &self,
        state: &SessionState,
        catalog: &CatalogManifest,
        image: bool,
    ) -> String {
        self.render_dynamic_prompt_inner(Some(state), Some(catalog), image)
    }

    #[must_use]
    pub(crate) fn render_tools_section(&self, catalog: &CatalogManifest) -> String {
        if self.candidate_ops.is_empty() {
            return String::new();
        }
        let mut out = String::from("TOOLS:\n");
        for op in &self.candidate_ops {
            if let Some(card) = catalog.action(op) {
                out.push_str(&card.render_micro_card());
                out.push('\n');
            } else if let Some(read) = catalog.read(op) {
                out.push_str(&read.render_micro_card());
                out.push('\n');
            } else if let Some(guide) = catalog.guide(op) {
                out.push_str(&guide.render_micro_card());
                out.push('\n');
            }
        }
        out
    }

    #[must_use]
    pub(crate) fn render_context_section(&self, state: Option<&SessionState>) -> String {
        let mut out = String::new();
        if let Some(st) = state {
            out.push_str(&st.render_session_state());
        }
        if !self.values.is_empty() {
            out.push_str("VALUES:");
            for value in &self.values {
                out.push(' ');
                out.push_str(&value.handle);
                out.push('=');
                out.push_str(&vault_text(&value.normalized));
                if value.from_prior_reply {
                    out.push_str("(prior reply)");
                }
            }
            out.push('\n');
        }
        if !self.entities.is_empty() || !self.ambiguous.is_empty() {
            out.push_str("ENTITIES:");
            for entity in &self.entities {
                out.push(' ');
                out.push_str(&entity.handle);
                out.push('=');
                out.push_str(&vault_text(&entity.title));
                if let Some(idx) = self
                    .visible_ids
                    .iter()
                    .position(|id| id == &entity.entity_id)
                {
                    out.push_str(&format!("[#{}]", idx + 1));
                }
                if entity.exact {
                    out.push_str("[EXACT]");
                }
                if entity.last_committed {
                    out.push_str("[LAST_COMMITTED]");
                }
                if entity.deleted {
                    out.push_str("[DELETED]");
                }
            }
            for group in &self.ambiguous {
                let refs: Vec<&str> = group.candidates.iter().map(|c| c.handle.as_str()).collect();
                out.push(' ');
                out.push_str(&group.handle);
                out.push('=');
                out.push_str(&vault_text(&group.surface));
                out.push_str("[AMBIGUOUS: ");
                out.push_str(&refs.join(", "));
                out.push(']');
            }
            out.push('\n');
        }
        if !self.ocr_lines.is_empty() {
            out.push_str("OCR:\n");
            for line in &self.ocr_lines {
                out.push_str(&vault_text(line));
                out.push('\n');
            }
        }
        out.push_str(&vault_text(&self.user_text));
        out
    }

    pub fn fit_token_budget_for_input(
        &mut self,
        state: &SessionState,
        catalog: &CatalogManifest,
        _image: bool,
        count: impl Fn(&str) -> usize,
    ) {
        if count(&self.render_tools_section(catalog)) > TOOLS_TOKEN_BUDGET {
            let ranked = std::mem::take(&mut self.candidate_ops);
            for seed in &ranked {
                if self.candidate_ops.contains(seed) {
                    continue;
                }
                let start = self.candidate_ops.len();
                self.candidate_ops.push(seed.clone());
                let mut idx = start;
                while idx < self.candidate_ops.len() {
                    for sibling in catalog.siblings_for(&self.candidate_ops[idx]) {
                        if !self.candidate_ops.iter().any(|s| s == sibling) {
                            self.candidate_ops.push(sibling.to_owned());
                        }
                    }
                    idx += 1;
                }
                if count(&self.render_tools_section(catalog)) > TOOLS_TOKEN_BUDGET {
                    if start > 0 {
                        self.candidate_ops.truncate(start);
                    }
                    break;
                }
            }
        }

        while !self.ocr_lines.is_empty()
            && count(&self.render_context_section(Some(state))) > CONTEXT_TOKEN_BUDGET
        {
            self.ocr_lines.pop();
        }
    }

    fn render_dynamic_prompt_inner(
        &self,
        state: Option<&SessionState>,
        catalog: Option<&CatalogManifest>,
        image: bool,
    ) -> String {
        let mut out = String::from("<|im_start|>user\n");
        if image {
            out.push_str("<__media__>\n");
        }
        if let Some(cat) = catalog {
            out.push_str(&self.render_tools_section(cat));
        }
        out.push_str(&self.render_context_section(state));
        out.push_str(crate::state::ASSISTANT_START);
        out
    }
}

use crate::escape::vault_text;
use crate::ground::GroundedTurn;
use crate::manifest::CatalogManifest;
use crate::state::SessionState;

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
    pub(crate) fn render_context_section(&self, state: Option<&SessionState>) -> String {
        let mut out = String::new();
        if let Some(st) = state {
            let focus_handle = st.focus_entity.as_ref().and_then(|focus| {
                self.entities
                    .iter()
                    .find(|e| !e.deleted && e.entity_id == focus.entity_id)
                    .map(|e| e.handle.as_str())
            });
            out.push_str(&st.render_session_state_with_focus(focus_handle));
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
                if !entity.kind.is_empty() {
                    out.push('(');
                    out.push_str(&vault_text(&entity.kind));
                    out.push(')');
                }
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
                let shared_kind = group
                    .candidates
                    .first()
                    .map(|c| c.kind.as_str())
                    .filter(|k| !k.is_empty() && group.candidates.iter().all(|c| c.kind == *k));
                out.push(' ');
                out.push_str(&group.handle);
                if let Some(kind) = shared_kind {
                    out.push('(');
                    out.push_str(&vault_text(kind));
                    out.push(')');
                }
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
        _catalog: &CatalogManifest,
        _image: bool,
        count: impl Fn(&str) -> usize,
    ) {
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
            let delta = cat.render_extra_tools_delta(crate::manifest::compiled_manifest());
            if !delta.is_empty() {
                out.push_str(&delta);
                out.push('\n');
            }
        }
        out.push_str(&self.render_context_section(state));
        out.push_str(crate::state::ASSISTANT_START);
        out
    }
}

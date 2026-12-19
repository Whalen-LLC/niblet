pub const SOUL_FILE: &str = "SOUL.md";
pub const README_FILE: &str = "README.md";
pub const VIEW_FILE: &str = "VIEW.mdx";

pub fn render_soul(slug: &str, title: &str, description: &str) -> String {
    let heading = if title.trim().is_empty() { slug } else { title };
    let purpose = if description.trim().is_empty() {
        "Maintain structured records and clear summaries for this smart doc."
    } else {
        description
    };

    format!(
        "# {heading} — Soul\n\n\
         ## Goal\n\n\
         {purpose}\n\n\
         ## Directives\n\n\
         - Append incoming observations to `_niblet_events` before deriving state.\n\
         - Keep relational tables normalized and up to date.\n\
         - Refresh `VIEW.mdx` so people and AI agents can scan current state quickly.\n\n\
         ## Rules\n\n\
         - Never rewrite or delete historical entries in `_niblet_events`.\n\
         - Prefer explicit schema evolution over ad-hoc unstructured blobs.\n"
    )
}

pub fn render_readme(slug: &str, title: &str, description: &str) -> String {
    let heading = if title.trim().is_empty() { slug } else { title };
    let overview = if description.trim().is_empty() {
        "Overview of what this smart doc tracks."
    } else {
        description
    };

    format!(
        "# {heading}\n\n\
         {overview}\n\n\
         ## Bundle Contents\n\n\
         - `SOUL.md` — persona, goal, directives, and operating rules.\n\
         - `README.md` — overview of this smart doc (`{slug}`).\n\
         - `VIEW.mdx` — derived summary projection for people and AI.\n\
         - `data.sqlite` — per-doc SQLite database.\n"
    )
}

pub fn render_view(slug: &str, title: &str, description: &str) -> String {
    let heading = if title.trim().is_empty() { slug } else { title };
    let subtitle = if description.trim().is_empty() {
        "No summary recorded yet."
    } else {
        description
    };

    format!(
        "# {heading}\n\n\
         > {subtitle}\n\n\
         ## Current State\n\n\
         _No derived projections have been written yet._\n"
    )
}

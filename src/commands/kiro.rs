//! `pommier completions kiro` — la spec d'autocomplétion de Kiro.
//!
//! **Kiro** (l'outil d'Amazon, héritier de Q et de Fig) montre une liste
//! déroulante de sous-commandes pendant qu'on tape. Il ne lit pas les
//! complétions de zsh : il lit des *specs* JavaScript, dans
//! `~/.fig/autocomplete/build/<outil>.js` — le chemin que cocker emploie déjà.
//!
//! La spec est **engendrée depuis la grammaire clap** (`clap_complete_fig`),
//! comme les complétions bash et zsh : elle ne peut pas retarder sur les
//! commandes. `clap_complete_fig` écrit du TypeScript (`const completion:
//! Fig.Spec = …`) ; Kiro charge du JavaScript : seule l'annotation de type
//! est retirée, l'objet est du JavaScript valide tel quel.

use std::path::Path;

use super::Outcome;
use crate::ui::{Failure, Icon, line, sub_line};

const TS_HEAD: &str = "const completion: Fig.Spec = {";

/// La spec, en JavaScript que Kiro charge.
pub fn spec(cmd: &mut clap::Command) -> Result<String, Failure> {
    let mut buf = Vec::new();
    clap_complete::generate(clap_complete_fig::Fig, cmd, "pommier", &mut buf);
    let ts =
        String::from_utf8(buf).map_err(|e| Failure::new("The generated spec is not UTF-8").reason(e.to_string()))?;
    if !ts.contains(TS_HEAD) {
        return Err(Failure::new("Unexpected spec format from clap_complete_fig")
            .reason(format!("expected `{TS_HEAD}`"))
            .code("internal"));
    }
    Ok(ts.replacen(TS_HEAD, "const completion = {", 1))
}

pub fn run(cmd: &mut clap::Command, install: bool, home: &Path) -> Result<Outcome, Failure> {
    let js = spec(cmd)?;
    if !install {
        print!("{js}");
        return Ok(Outcome::Done);
    }
    let dir = home.join(".fig/autocomplete/build");
    std::fs::create_dir_all(&dir)
        .map_err(|e| Failure::new(format!("Cannot create {}", dir.display())).reason(e.to_string()))?;
    let target = dir.join("pommier.js");
    std::fs::write(&target, js)
        .map_err(|e| Failure::new(format!("Cannot write {}", target.display())).reason(e.to_string()))?;
    println!("{}", line(Icon::Success, "Kiro", "pommier.js", "Installed", Some(&target.display().to_string())));
    println!("{}", sub_line("next", "open a new terminal, type `pommier ` — the list appears"));
    println!("{}", sub_line("update", "after each `brew upgrade pommier`, run this again"));
    Ok(Outcome::Done)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// La spec est du JavaScript (plus d'annotation TypeScript), exportée
    /// par défaut, et elle nomme les sous-commandes réelles.
    #[test]
    fn the_spec_is_javascript_and_names_the_commands() {
        let mut cmd = clap::Command::new("pommier")
            .subcommand(clap::Command::new("versions"))
            .subcommand(clap::Command::new("assets").subcommand(clap::Command::new("push")));
        let js = spec(&mut cmd).expect("spec");
        assert!(!js.contains("Fig.Spec"), "annotation TypeScript retirée");
        assert!(js.contains("export default completion"));
        assert!(js.contains("\"versions\"") && js.contains("\"push\""));
    }
}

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

/// La première ligne de la spec : la version qui l'a écrite. C'est elle qui
/// dit, en une lecture, si la spec installée retarde sur le binaire.
fn header() -> String {
    format!("// pommier {} — engendré par `pommier completions kiro`", env!("CARGO_PKG_VERSION"))
}

fn spec_path(home: &Path) -> std::path::PathBuf {
    home.join(".fig/autocomplete/build/pommier.js")
}

/// **La spec se tient à jour d'elle-même.** Homebrew ne peut pas l'écrire :
/// son `post_install` tourne dans un sandbox qui interdit `~/.fig`
/// (« Operation not permitted », mesuré à la 1.0.3). Donc, à chaque
/// lancement : si l'utilisateur l'a installée une fois et qu'elle date d'une
/// autre version, on la réécrit. Une ligne lue ; une écriture par mise à
/// jour ; aucun échec ne remonte — l'autocomplétion n'empêche jamais une
/// commande.
pub fn refresh_if_stale(cmd: &mut clap::Command, home: &Path) {
    let path = spec_path(home);
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    if text.lines().next() == Some(header().as_str()) {
        return;
    }
    if let Ok(js) = spec(cmd) {
        let _ = std::fs::write(&path, js);
    }
}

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
    Ok(format!("{}\n{}", header(), ts.replacen(TS_HEAD, "const completion = {", 1)))
}

pub fn run(cmd: &mut clap::Command, install: bool, home: &Path) -> Result<Outcome, Failure> {
    let js = spec(cmd)?;
    if !install {
        print!("{js}");
        return Ok(Outcome::Done);
    }
    let target = spec_path(home);
    if let Some(dir) = target.parent() {
        std::fs::create_dir_all(dir)
            .map_err(|e| Failure::new(format!("Cannot create {}", dir.display())).reason(e.to_string()))?;
    }
    std::fs::write(&target, js)
        .map_err(|e| Failure::new(format!("Cannot write {}", target.display())).reason(e.to_string()))?;
    println!("{}", line(Icon::Success, "Kiro", "pommier.js", "Installed", Some(&target.display().to_string())));
    println!("{}", sub_line("next", "open a new terminal, type `pommier ` — the list appears"));
    println!("{}", sub_line("update", "automatic — pommier rewrites it after each upgrade"));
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
        assert!(js.starts_with("// pommier "), "la version en première ligne");
    }

    #[test]
    fn a_stale_spec_is_rewritten_and_an_absent_one_is_not_created() {
        let home = std::env::temp_dir().join(format!("pommier-kiro-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&home);
        let mut cmd = clap::Command::new("pommier").subcommand(clap::Command::new("versions"));
        refresh_if_stale(&mut cmd, &home);
        assert!(!spec_path(&home).exists(), "jamais installée : on ne la crée pas");
        std::fs::create_dir_all(spec_path(&home).parent().expect("parent")).expect("dossier");
        std::fs::write(spec_path(&home), "// pommier 0.0.1\nancienne").expect("écriture");
        refresh_if_stale(&mut cmd, &home);
        let now = std::fs::read_to_string(spec_path(&home)).expect("lecture");
        assert_eq!(now.lines().next(), Some(header().as_str()));
        let _ = std::fs::remove_dir_all(&home);
    }
}

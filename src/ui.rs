//! L'interface du terminal — la charte UX de cocker (`cocker/docs/UX-CHARTER.md`),
//! transposée en Rust, comme dans `vm`.
//!
//! **Une seule source de vérité** pour les icônes, les couleurs et la forme
//! des lignes : aucune commande n'écrit de code ANSI elle-même. C'est ce qui
//! rend l'outil prévisible — le même `✓` vert veut dire la même chose partout.
//!
//! **Un écart délibéré à la charte de cocker : pas de `dim` sur ce qui
//! compte.** Le gris atténué (`ESC[2m`) est illisible en fond sombre pour un
//! œil à 0,6/10. Il ne sert ici qu'aux décorations (`└`), jamais à une
//! valeur qu'on doit lire.

use std::io::{IsTerminal, Write};
use std::sync::Arc;
use std::sync::OnceLock;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

/// Ce que le terminal accepte. Calculé une fois : la réponse ne change pas
/// pendant la vie du processus.
struct Capabilities {
    color: bool,
    animation: bool,
}

/// Les règles de cocker (§10), dans l'ordre où elles priment :
/// 1. `NO_COLOR` (n'importe quelle valeur) → ni couleur ni animation ;
/// 2. `FORCE_COLOR` → la couleur même hors terminal (CI) ;
/// 3. pas un terminal (`| grep`, `> fichier`) → texte nu.
fn capabilities() -> &'static Capabilities {
    static C: OnceLock<Capabilities> = OnceLock::new();
    C.get_or_init(|| {
        let terminal = std::io::stdout().is_terminal();
        let color = if std::env::var_os("NO_COLOR").is_some() {
            false
        } else {
            std::env::var_os("FORCE_COLOR").is_some() || terminal
        };
        Capabilities { color, animation: color && terminal }
    })
}

#[derive(Clone, Copy)]
pub enum Tone {
    Success,  // vert
    Failure,  // rouge
    Progress, // cyan
    Warning,  // jaune
    Accent,   // magenta — identifiants, codes de langue
    Bold,
    Dim, // gris — décoration seulement
}

impl Tone {
    fn ansi(self) -> &'static str {
        match self {
            Tone::Success => "\x1b[32m",
            Tone::Failure => "\x1b[31m",
            Tone::Progress => "\x1b[36m",
            Tone::Warning => "\x1b[33m",
            Tone::Accent => "\x1b[35m",
            Tone::Bold => "\x1b[1m",
            Tone::Dim => "\x1b[2m",
        }
    }
}

/// Peindre un texte — ou le rendre tel quel si le terminal ne veut pas de
/// couleur. Le seul endroit du programme qui écrit un code ANSI.
pub fn paint(text: &str, c: Tone) -> String {
    if capabilities().color { format!("{}{text}\x1b[0m", c.ansi()) } else { text.to_owned() }
}

#[derive(Clone, Copy)]
pub enum Icon {
    Success, // ✓
    Failure, // ✗
    Action,  // →
    Item,    // •
    Warning, // ⚠
}

impl Icon {
    pub fn glyph(self) -> &'static str {
        match self {
            Icon::Success => "✓",
            Icon::Failure => "✗",
            Icon::Action => "→",
            Icon::Item => "•",
            Icon::Warning => "⚠",
        }
    }
    pub fn color(self) -> Tone {
        match self {
            Icon::Success => Tone::Success,
            Icon::Failure => Tone::Failure,
            Icon::Action => Tone::Progress,
            Icon::Item => Tone::Accent,
            Icon::Warning => Tone::Warning,
        }
    }
}

/// Largeur de la colonne « type » : le plus long type (`Placement`) + marge.
const TYPE_WIDTH: usize = 10;

/// La **ligne d'action universelle** de cocker (§4) :
///
/// ```text
///  ✓ Version    1.0.10                 Editable  fr-FR
///  │ │          │                      │         └ détail
///  │ │          │                      └ statut, couleur de l'icône
///  │ │          └ nom, en gras
///  │ └ type d'objet
///  └ icône
/// ```
pub fn line(icon: Icon, kind: &str, name: &str, status: &str, detail: Option<&str>) -> String {
    let mut s = format!(
        " {} {:<TYPE_WIDTH$}  {}  {}",
        paint(icon.glyph(), icon.color()),
        kind,
        paint(name, Tone::Bold),
        paint(status, icon.color()),
    );
    if let Some(d) = detail.filter(|d| !d.is_empty()) {
        s.push_str("  ");
        s.push_str(d);
    }
    s
}

/// Une ligne de détail, sous une ligne d'action : `   └ locale : fr-FR`.
pub fn sub_line(label: &str, value: &str) -> String {
    format!("   {} {label:<7}: {value}", paint("└", Tone::Dim))
}

/// Une commande à taper, mise en évidence : `` `pommier assets push` ``.
pub fn command(c: &str) -> String {
    paint(&format!("`{c}`"), Tone::Progress)
}

/// Une erreur qui répond à trois questions (§6) — *quoi*, *pourquoi*,
/// *comment réparer*. Sur `stderr`, pour ne pas salir un tube.
#[derive(Debug)]
pub struct Failure {
    pub what: String,
    pub reason: Option<String>,
    pub hint: Option<String>,
    /// Le code stable d'une erreur (`no-credentials`, `no-editable-version`…),
    /// pour que `--json` et les scripts réagissent sans lire la prose.
    pub code: Option<&'static str>,
}

impl Failure {
    pub fn new(what: impl Into<String>) -> Self {
        Failure { what: what.into(), reason: None, hint: None, code: None }
    }
    pub fn reason(mut self, w: impl Into<String>) -> Self {
        self.reason = Some(w.into());
        self
    }
    pub fn hint(mut self, h: impl Into<String>) -> Self {
        self.hint = Some(h.into());
        self
    }
    pub fn code(mut self, c: &'static str) -> Self {
        self.code = Some(c);
        self
    }
    pub fn print(&self) {
        // stdout d'abord : il est mis en tampon quand on le redirige, stderr
        // non — sans ce `flush`, l'erreur passerait avant ce qu'elle commente.
        let _ = std::io::stdout().flush();
        let icon = Icon::Failure;
        eprintln!(" {} {}", paint(icon.glyph(), icon.color()), paint(&self.what, icon.color()));
        // Une raison sur plusieurs lignes (le détail d'Apple) garde son
        // alignement : chaque ligne suivante est indentée comme la première.
        if let Some(w) = &self.reason {
            eprintln!("   reason : {}", w.replace('\n', "\n            "));
        }
        if let Some(h) = &self.hint {
            eprintln!("   hint   : {h}");
        }
    }
}

/// `1.2s`, `2m 05s` — la durée d'une action (principe n° 2 : toujours la
/// montrer au-delà d'une demi-seconde).
pub fn duration(d: Duration) -> String {
    let s = d.as_secs_f64();
    if s < 60.0 { format!("{s:.1}s") } else { format!("{}m {:02}s", d.as_secs() / 60, d.as_secs() % 60) }
}

/// Le spinner Braille de cocker (§8.1), à 80 ms par image.
///
/// Un **fil d'exécution** (thread) redessine la ligne pendant que le fil
/// principal attend ; un `AtomicBool` partagé lui dit de s'arrêter. Le pont
/// avec JS : un `setInterval` qu'on `clearInterval` à la fin — ici, il faut
/// en plus `join` le fil, pour qu'il ait effacé sa ligne avant qu'on écrive.
///
/// Hors terminal (CI) : aucune animation, une seule ligne `→` statique.
pub struct Spinner {
    stop: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
    started: Instant,
}

const FRAMES: [&str; 10] = ["⠋", "⠙", "⠹", "⠸", "⠼", "⠴", "⠦", "⠧", "⠇", "⠏"];

impl Spinner {
    pub fn launch(text: String) -> Self {
        let stop = Arc::new(AtomicBool::new(false));
        let started = Instant::now();
        if !capabilities().animation {
            println!(" {} {text}", paint("→", Tone::Progress));
            return Spinner { stop, thread: None, started };
        }
        let flag = Arc::clone(&stop);
        let thread = thread::spawn(move || {
            let mut i = 0;
            while !flag.load(Ordering::Relaxed) {
                let frame = paint(FRAMES[i % FRAMES.len()], Tone::Progress);
                let elapsed = duration(started.elapsed());
                // `\r` revient en début de ligne, `ESC[2K` l'efface.
                print!("\r\x1b[2K {frame} {text}  {elapsed}");
                let _ = std::io::stdout().flush();
                i += 1;
                thread::sleep(Duration::from_millis(80));
            }
            print!("\r\x1b[2K");
            let _ = std::io::stdout().flush();
        });
        Spinner { stop, thread: Some(thread), started }
    }

    /// Arrêter l'animation et rendre la durée écoulée.
    pub fn stop(mut self) -> Duration {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
        self.started.elapsed()
    }
}

/// L'état vide d'une liste (*empty state*, §5) : pas d'en-tête, une seule
/// ligne qui dit quoi faire. Un tableau vide avec ses colonnes ressemble à
/// une panne.
pub fn empty(what: &str, next: &str) -> String {
    format!(" {what} — {}", command(next))
}

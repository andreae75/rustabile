//! Ctrl+I: tutto quello che si sa del brano in corso (file, audio, tag, copertina).

use gtk::prelude::*;
use gtk::{gio, glib};
use lofty::file::{AudioFile, TaggedFileExt};
use lofty::tag::ItemValue;

use rustabile_nucleo::qualita::{canali, khz, testo_durata};
use rustabile_nucleo::{Testo, t};

use crate::Stato;

type Righe = Vec<(String, String)>;

thread_local! {
    /// La finestra aperta, se c'è: Ctrl+I la apre e la richiude.
    static APERTA: glib::WeakRef<gtk::Window> = glib::WeakRef::new();
}

/// "TrackTitle" → "Track Title".
fn spaziato(nome: &str) -> String {
    let mut testo = String::new();
    let mut prima_minuscola = false;
    for c in nome.chars() {
        if c.is_uppercase() && prima_minuscola {
            testo.push(' ');
        }
        prima_minuscola = c.is_lowercase();
        testo.push(c);
    }
    testo
}

fn grandezza(byte: u64) -> String {
    format!("{:.1} MB", byte as f64 / 1e6).replace('.', ",")
}

/// L'immagine nella cartella del brano (cover.jpg, folder.png…), se non ce n'è una
/// dentro il file.
fn copertina_in_cartella(brano: &std::path::Path) -> Option<Vec<u8>> {
    const NOMI: [&str; 4] = ["cover", "folder", "front", "albumart"];
    let mut trovate: Vec<(usize, std::path::PathBuf)> = std::fs::read_dir(brano.parent()?)
        .ok()?
        .filter_map(|voce| {
            let percorso = voce.ok()?.path();
            let estensione = percorso.extension()?.to_str()?.to_lowercase();
            let nome = percorso.file_stem()?.to_str()?.to_lowercase();
            let quanto = NOMI.iter().position(|n| nome == *n)?;
            ["jpg", "jpeg", "png"]
                .contains(&estensione.as_str())
                .then_some((quanto, percorso))
        })
        .collect();
    trovate.sort();
    std::fs::read(&trovate.first()?.1).ok()
}

/// Le righe di un file locale: audio e tag, più la copertina se c'è.
fn dal_file(percorso: &std::path::Path, righe: &mut Righe) -> Option<Vec<u8>> {
    righe.push(("File".into(), percorso.display().to_string()));
    if let Ok(m) = std::fs::metadata(percorso) {
        righe.push((t(Testo::Dimensione).into(), grandezza(m.len())));
    }
    let file = lofty::read_from_path(percorso).ok()?;
    let p = file.properties();
    righe.push((
        t(Testo::ColonnaDurata).into(),
        testo_durata(Some(p.duration().as_secs())),
    ));
    righe.push((
        t(Testo::Formato).into(),
        spaziato(&format!("{:?}", file.file_type())),
    ));
    if let Some(b) = p.audio_bitrate() {
        righe.push(("Bitrate".into(), format!("{b} kbps")));
    }
    if let Some(hz) = p.sample_rate() {
        righe.push((t(Testo::Frequenza).into(), khz(hz as i32)));
    }
    if let Some(b) = p.bit_depth() {
        righe.push(("Bit".into(), b.to_string()));
    }
    if let Some(n) = p.channels() {
        righe.push((t(Testo::Canali).into(), canali(i32::from(n))));
    }
    let mut copertina = None;
    for tag in file.tags() {
        for item in tag.items() {
            let valore = match item.value() {
                ItemValue::Text(v) | ItemValue::Locator(v) => v.trim().to_string(),
                ItemValue::Binary(v) => format!("{} byte", v.len()),
            };
            let nome = spaziato(&format!("{:?}", item.key()));
            // Un MP3 può avere le stesse cose in due tipi di tag: una volta basta.
            if !valore.is_empty() && !righe.iter().any(|(n, v)| *n == nome && *v == valore) {
                righe.push((nome, valore));
            }
        }
        if copertina.is_none() {
            copertina = tag.pictures().first().map(|p| p.data().to_vec());
        }
    }
    copertina
}

/// Apre la finestra con le informazioni sul brano in corso.
pub fn mostra(genitore: &gtk::ApplicationWindow, stato: &Stato) {
    if let Some(aperta) = APERTA.with(|a| a.upgrade()).filter(|w| w.is_visible()) {
        aperta.close();
        return;
    }
    let Some(voce) = stato.coda.corrente.and_then(|i| stato.coda.voci.get(i)) else {
        return;
    };
    let mut righe: Righe = vec![(t(Testo::ColonnaTitolo).into(), voce.nome.clone())];
    let mut copertina = None;
    let mut alta = 480;
    match gio::File::for_uri(&voce.uri).path() {
        Some(percorso) => {
            copertina =
                dal_file(&percorso, &mut righe).or_else(|| copertina_in_cartella(&percorso));
            // La durata è quella che vede il lettore: nelle intestazioni di certi
            // MP3 c'è solo una stima.
            if let Some(secondi) = stato.segno.durate.nota(&voce.uri) {
                let nome = t(Testo::ColonnaDurata);
                if let Some(riga) = righe.iter_mut().find(|(n, _)| n == nome) {
                    riga.1 = testo_durata(Some(secondi));
                }
            }
        }
        // Una radio: quello che trasmette.
        None => {
            let q = &stato.qualita;
            righe.push(("URL".into(), voce.uri.clone()));
            if let Some(s) = &q.stazione {
                righe.push((t(Testo::Stazione).into(), s.clone()));
            }
            if let Some(b) = &q.in_onda {
                righe.push((t(Testo::InOnda).into(), b.clone()));
            }
            if q.codec.is_some() {
                righe.push((t(Testo::Formato).into(), q.formato()));
            }
            if let Some(b) = q.bitrate {
                righe.push(("Bitrate".into(), format!("{} kbps", b / 1000)));
            }
        }
    }

    let griglia = gtk::Grid::new();
    griglia.set_column_spacing(12);
    griglia.set_row_spacing(4);
    for (riga, (nome, valore)) in righe.iter().enumerate() {
        let n = gtk::Label::new(Some(nome));
        n.set_xalign(1.0);
        n.set_yalign(0.0);
        n.add_css_class("dim-label");
        let v = gtk::Label::new(Some(valore));
        v.set_xalign(0.0);
        v.set_hexpand(true);
        v.set_wrap(true);
        v.set_wrap_mode(gtk::pango::WrapMode::WordChar);
        v.set_max_width_chars(34);
        // Si può selezionare e copiare.
        v.set_selectable(true);
        v.set_focusable(false);
        griglia.attach(&n, 0, riga as i32, 1, 1);
        griglia.attach(&v, 1, riga as i32, 1, 1);
    }

    let colonna = gtk::Box::new(gtk::Orientation::Vertical, 12);
    colonna.set_margin_top(12);
    colonna.set_margin_bottom(12);
    colonna.set_margin_start(12);
    colonna.set_margin_end(12);
    if let Some(immagine) = copertina
        .and_then(|dati| gtk::gdk::Texture::from_bytes(&glib::Bytes::from_owned(dati)).ok())
    {
        let figura = gtk::Image::from_paintable(Some(&immagine));
        figura.set_pixel_size(200);
        colonna.append(&figura);
        // Con la copertina serve più posto.
        alta = 620;
    }
    colonna.append(&griglia);

    let scorrimento = gtk::ScrolledWindow::new();
    scorrimento.set_child(Some(&colonna));
    scorrimento.set_hscrollbar_policy(gtk::PolicyType::Never);

    let finestra = gtk::Window::builder()
        .title(t(Testo::InfoBrano))
        .transient_for(genitore)
        .default_width(440)
        .default_height(alta)
        .child(&scorrimento)
        .build();
    // Esc chiude, e anche di nuovo Ctrl+I.
    let tasti = gtk::EventControllerKey::new();
    let w = finestra.clone();
    tasti.connect_key_pressed(move |_, tasto, _, modificatori| {
        let ctrl_i = modificatori.contains(gtk::gdk::ModifierType::CONTROL_MASK)
            && matches!(tasto, gtk::gdk::Key::i | gtk::gdk::Key::I);
        if tasto == gtk::gdk::Key::Escape || ctrl_i {
            w.close();
            glib::Propagation::Stop
        } else {
            glib::Propagation::Proceed
        }
    });
    finestra.add_controller(tasti);
    APERTA.with(|a| a.set(Some(&finestra)));
    finestra.present();
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn nomi_e_grandezze() {
        assert_eq!(spaziato("TrackTitle"), "Track Title");
        assert_eq!(spaziato("Mpeg"), "Mpeg");
        assert_eq!(grandezza(4_250_000), "4,2 MB");
    }

    #[test]
    fn copertina_accanto_al_brano() {
        let d = std::env::temp_dir().join(format!("rustabile-copertina-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        let brano = d.join("01.mp3");
        assert_eq!(copertina_in_cartella(&brano), None);
        std::fs::write(d.join("Folder.JPG"), b"folder").unwrap();
        std::fs::write(d.join("altro.jpg"), b"altro").unwrap();
        assert_eq!(copertina_in_cartella(&brano), Some(b"folder".to_vec()));
        std::fs::write(d.join("cover.png"), b"cover").unwrap();
        assert_eq!(copertina_in_cartella(&brano), Some(b"cover".to_vec()));
        std::fs::remove_dir_all(&d).unwrap();
    }
}

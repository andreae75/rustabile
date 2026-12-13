//! "Riprendi dove eri": la playlist, il brano e il punto in cui si era.
//! Sta in `~/.local/share/rustabile/sessione.tsv`: prima riga "brano, secondi",
//! poi una voce per riga (indirizzo, durata, playlist di provenienza, nome e,
//! per le tracce di un .cue, inizio e fine nel file).

use std::path::{Path, PathBuf};

use crate::Voce;
use crate::voci::Tratto;

pub struct Sessione {
    pub voci: Vec<Voce>,
    pub corrente: Option<usize>,
    pub secondi: u64,
}

pub fn percorso() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_default()
        .join("rustabile")
        .join("sessione.tsv")
}

fn pulito(testo: &str) -> String {
    testo.replace(['\t', '\n', '\r'], " ")
}

/// Scrive la sessione; con una playlist vuota cancella quella salvata.
pub fn salva<'a>(
    file: &Path,
    voci: impl ExactSizeIterator<Item = (&'a Voce, Option<u64>)>,
    corrente: Option<usize>,
    secondi: u64,
) -> std::io::Result<()> {
    if voci.len() == 0 {
        return match std::fs::remove_file(file) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    }
    let brano = corrente.map_or(String::new(), |i| i.to_string());
    let mut testo = format!("{brano}\t{secondi}\n");
    for (voce, durata) in voci {
        let durata = durata.map_or(String::new(), |d| d.to_string());
        let origine = voce
            .origine
            .as_ref()
            .map_or(String::new(), |p| pulito(&p.to_string_lossy()));
        let testo_di = |s: &Option<String>| s.as_deref().map_or(String::new(), pulito);
        let (inizio, fine) = voce.tratto.map_or((String::new(), String::new()), |t| {
            (t.inizio.to_string(), t.fine.map_or(String::new(), |f| f.to_string()))
        });
        testo.push_str(&format!(
            "{}\t{durata}\t{origine}\t{}\t{inizio}\t{fine}\t{}\t{}\t{}\t{}\t{}\t{}\t{}\n",
            voce.uri,
            pulito(&voce.nome),
            testo_di(&voce.artista),
            testo_di(&voce.album),
            voce.numero.map_or(String::new(), |n| n.to_string()),
            testo_di(&voce.titolo),
            voce.anno.map_or(String::new(), |n| n.to_string()),
            voce.bitrate.map_or(String::new(), |n| n.to_string()),
            voce.dimensione.map_or(String::new(), |n| n.to_string()),
        ));
    }
    if let Some(cartella) = file.parent() {
        std::fs::create_dir_all(cartella)?;
    }
    // Prima in un file a parte, poi al suo posto: mai una sessione a metà.
    let nuovo = file.with_extension("nuovo");
    std::fs::write(&nuovo, testo)?;
    std::fs::rename(nuovo, file)
}

pub fn carica(file: &Path) -> Option<Sessione> {
    let testo = std::fs::read_to_string(file).ok()?;
    let mut righe = testo.lines();
    let (brano, secondi) = righe.next()?.split_once('\t')?;
    let voci: Vec<Voce> = righe
        .filter_map(|riga| {
            let mut campi = riga.split('\t');
            let (uri, durata, origine, nome) =
                (campi.next()?, campi.next()?, campi.next()?, campi.next()?);
            // Le sessioni salvate prima del .cue e delle colonne non hanno gli ultimi campi.
            let mut dopo = || campi.next().filter(|s| !s.is_empty());
            let (inizio, fine) = (dopo(), dopo());
            let tratto = inizio.and_then(|s| s.parse().ok()).map(|inizio| Tratto {
                inizio,
                fine: fine.and_then(|s| s.parse().ok()),
            });
            Some(Voce {
                uri: uri.to_string(),
                nome: nome.to_string(),
                durata: durata.parse().ok(),
                origine: (!origine.is_empty()).then(|| origine.into()),
                tratto,
                artista: dopo().map(String::from),
                album: dopo().map(String::from),
                numero: dopo().and_then(|s| s.parse().ok()),
                titolo: dopo().map(String::from),
                anno: dopo().and_then(|s| s.parse().ok()),
                bitrate: dopo().and_then(|s| s.parse().ok()),
                dimensione: dopo().and_then(|s| s.parse().ok()),
                ..Voce::default()
            })
        })
        .collect();
    if voci.is_empty() {
        return None;
    }
    Some(Sessione {
        corrente: brano.parse().ok().filter(|&i| i < voci.len()),
        secondi: secondi.parse().unwrap_or(0),
        voci,
    })
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn salva_e_ricarica() {
        let file = std::env::temp_dir()
            .join(format!("rustabile-sessione-{}", std::process::id()))
            .join("s.tsv");
        let voce = |nome: &str, origine: Option<&str>| Voce {
            uri: format!("file:///musica/{nome}.mp3"),
            nome: nome.into(),
            origine: origine.map(Into::into),
            ..Voce::default()
        };
        let mut traccia = voce("tre", None);
        traccia.tratto = Some(Tratto { inizio: 12.5, fine: None });
        traccia.album = Some("Disco".into());
        traccia.numero = Some(3);
        let voci = [voce("uno", None), voce("due", Some("/liste/a.m3u")), traccia];
        salva(&file, voci.iter().map(|v| (v, Some(61))), Some(1), 42).unwrap();
        let s = carica(&file).unwrap();
        assert_eq!((s.corrente, s.secondi, s.voci.len()), (Some(1), 42, 3));
        assert_eq!(s.voci[2].tratto, Some(Tratto { inizio: 12.5, fine: None }));
        assert_eq!(s.voci[1].tratto, None);
        assert_eq!((s.voci[2].album.as_deref(), s.voci[2].numero, s.voci[2].artista.as_deref()), (Some("Disco"), Some(3), None));
        assert_eq!(s.voci[1].nome, "due");
        assert_eq!(s.voci[1].durata, Some(61));
        assert_eq!(
            s.voci[1].origine.as_deref(),
            Some(Path::new("/liste/a.m3u"))
        );
        assert!(s.voci[0].origine.is_none());
        salva(&file, std::iter::empty(), None, 0).unwrap();
        assert!(carica(&file).is_none());
    }
}

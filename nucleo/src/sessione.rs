//! "Riprendi dove eri": la playlist, il brano e il punto in cui si era.
//! Sta in `~/.local/share/rustabile/sessione.tsv`: prima riga "brano, secondi",
//! poi una voce per riga (indirizzo, durata, playlist di provenienza, nome).

use std::path::{Path, PathBuf};

use crate::Voce;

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
        testo.push_str(&format!(
            "{}\t{durata}\t{origine}\t{}\n",
            voce.uri,
            pulito(&voce.nome)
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
            let mut campi = riga.splitn(4, '\t');
            let (uri, durata, origine, nome) =
                (campi.next()?, campi.next()?, campi.next()?, campi.next()?);
            Some(Voce {
                id: 0,
                uri: uri.to_string(),
                nome: nome.to_string(),
                durata: durata.parse().ok(),
                origine: (!origine.is_empty()).then(|| origine.into()),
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
            id: 0,
            uri: format!("file:///musica/{nome}.mp3"),
            nome: nome.into(),
            durata: None,
            origine: origine.map(Into::into),
        };
        let voci = [voce("uno", None), voce("due", Some("/liste/a.m3u"))];
        salva(&file, voci.iter().map(|v| (v, Some(61))), Some(1), 42).unwrap();
        let s = carica(&file).unwrap();
        assert_eq!((s.corrente, s.secondi, s.voci.len()), (Some(1), 42, 2));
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

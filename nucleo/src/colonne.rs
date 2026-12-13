//! Le colonne della playlist a griglia: quali ci sono, il loro nome nelle sei
//! lingue e cosa mostrano per ogni voce. Quali sono a vista lo sceglie chi
//! ascolta (clic destro sull'intestazione) e resta nelle impostazioni.

use crate::Voce;
use crate::lingua::{Lingua, lingua};
use crate::qualita::testo_durata;
use crate::voci::{estensione, percorso};

/// Una colonna possibile.
pub struct Colonna {
    pub id: &'static str,
    /// Larghezza iniziale, in punti.
    pub larga: f64,
    /// Si allarga con la finestra (il testo lungo), oppure resta stretta.
    pub elastica: bool,
    /// Numeri e durate stanno a destra.
    pub a_destra: bool,
}

const fn c(id: &'static str, larga: f64, elastica: bool, a_destra: bool) -> Colonna {
    Colonna { id, larga, elastica, a_destra }
}

/// Tutte le colonne, nell'ordine del menu.
pub const COLONNE: &[Colonna] = &[
    c("posizione", 36.0, false, true),
    c("suona", 22.0, false, false),
    c("artista", 140.0, true, false),
    c("album", 160.0, true, false),
    c("artista_album", 220.0, true, false),
    c("numero", 34.0, false, true),
    c("titolo", 220.0, true, false),
    c("anno", 44.0, false, true),
    c("durata", 56.0, false, true),
    c("formato", 52.0, false, false),
    c("bitrate", 70.0, false, true),
    c("nome_file", 200.0, true, false),
    c("estensione", 44.0, false, false),
    c("percorso", 260.0, true, false),
    c("dimensione", 70.0, false, true),
];

/// Quante sono.
pub const QUANTE: usize = 15;
const _: () = assert!(COLONNE.len() == QUANTE);

/// Quelle a vista la prima volta.
pub const PREDEFINITE: &[&str] = &["suona", "artista_album", "numero", "titolo", "durata"];

pub fn esiste(id: &str) -> bool {
    COLONNE.iter().any(|c| c.id == id)
}

pub fn colonna(id: &str) -> Option<&'static Colonna> {
    COLONNE.iter().find(|c| c.id == id)
}

/// Il nome della colonna, per l'intestazione e il menu.
pub fn nome(id: &str) -> &'static str {
    use Lingua::*;
    let l = lingua();
    let [it, en, de, es, fr, pt] = match id {
        "posizione" => ["N. in lista", "Item index", "Listenposition", "Posición", "Position", "Posição"],
        "suona" => ["In corso", "Playing", "Läuft", "Sonando", "En cours", "Tocando"],
        "artista" => ["Artista", "Artist", "Interpret", "Artista", "Artiste", "Artista"],
        "album" => ["Album", "Album", "Album", "Álbum", "Album", "Álbum"],
        "artista_album" => ["Artista / album", "Artist / album", "Interpret / Album", "Artista / álbum", "Artiste / album", "Artista / álbum"],
        "numero" => ["N.", "No.", "Nr.", "N.º", "N°", "N.º"],
        "titolo" => ["Titolo", "Title", "Titel", "Título", "Titre", "Título"],
        "anno" => ["Anno", "Year", "Jahr", "Año", "Année", "Ano"],
        "durata" => ["Durata", "Length", "Dauer", "Duración", "Durée", "Duração"],
        "formato" => ["Formato", "Codec", "Format", "Formato", "Format", "Formato"],
        "bitrate" => ["Bitrate", "Bitrate", "Bitrate", "Tasa de bits", "Débit", "Taxa de bits"],
        "nome_file" => ["Nome file", "File name", "Dateiname", "Nombre de archivo", "Nom du fichier", "Nome do arquivo"],
        "estensione" => ["Estensione", "Extension", "Endung", "Extensión", "Extension", "Extensão"],
        "percorso" => ["Percorso", "File path", "Pfad", "Ruta", "Chemin", "Caminho"],
        "dimensione" => ["Dimensione", "File size", "Größe", "Tamaño", "Taille", "Tamanho"],
        _ => ["", "", "", "", "", ""],
    };
    match l {
        It => it,
        En => en,
        De => de,
        Es => es,
        Fr => fr,
        Pt => pt,
    }
}

/// "12,3 MB".
fn testo_dimensione(byte: u64) -> String {
    let mb = byte as f64 / 1_000_000.0;
    if mb >= 1000.0 {
        format!("{:.2} GB", mb / 1000.0)
    } else if mb >= 10.0 {
        format!("{mb:.0} MB")
    } else {
        format!("{mb:.1} MB")
    }
}

/// Cosa mostra la colonna `id` per la voce `indice` (contato da 0).
pub fn valore(id: &str, voce: &Voce, indice: usize, in_corso: bool) -> String {
    let file = percorso(&voce.uri);
    let est = || estensione(&voce.uri);
    match id {
        "posizione" => (indice + 1).to_string(),
        "suona" => if in_corso { "▶" } else { "" }.into(),
        "artista" => voce.artista.clone().unwrap_or_default(),
        "album" => voce.album.clone().unwrap_or_default(),
        "artista_album" => voce.artista_album(),
        "numero" => voce.numero.map_or(String::new(), |n| format!("{n:02}")),
        "titolo" => voce.titolo_o_nome().to_string(),
        "anno" => voce.anno.map_or(String::new(), |a| a.to_string()),
        "durata" => testo_durata(voce.durata),
        "formato" => match file {
            Some(_) => est().to_uppercase(),
            None => "Radio".into(),
        },
        "bitrate" => voce.bitrate.map_or(String::new(), |b| format!("{b} kbps")),
        "nome_file" => file
            .as_ref()
            .and_then(|p| p.file_name())
            .map_or(String::new(), |n| n.to_string_lossy().into_owned()),
        "estensione" => if file.is_some() { est() } else { String::new() },
        "percorso" => file.map_or_else(|| voce.uri.clone(), |p| p.to_string_lossy().into_owned()),
        "dimensione" => voce.dimensione.map_or(String::new(), testo_dimensione),
        _ => String::new(),
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn predefinite_esistono_e_valori() {
        assert!(PREDEFINITE.iter().all(|c| esiste(c)));
        let voce = Voce {
            uri: "file:///musica/Disco/01%20Uno.flac".into(),
            nome: "Uno".into(),
            numero: Some(1),
            durata: Some(357),
            dimensione: Some(388_933_723),
            ..Voce::default()
        };
        assert_eq!(valore("posizione", &voce, 4, false), "5");
        assert_eq!(valore("numero", &voce, 0, false), "01");
        assert_eq!(valore("durata", &voce, 0, false), "5:57");
        assert_eq!(valore("formato", &voce, 0, false), "FLAC");
        assert_eq!(valore("nome_file", &voce, 0, false), "01 Uno.flac");
        assert_eq!(valore("dimensione", &voce, 0, false), "389 MB");
        assert_eq!(valore("suona", &voce, 0, true), "▶");
    }
}

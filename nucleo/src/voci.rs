//! Le voci della playlist: file, cartelle, playlist, fogli .cue e radio, sempre come URI.
//!
//! Le playlist possono stare anche in rete: chi chiama passa la funzione che
//! legge il contenuto di un indirizzo (GIO sotto GTK, HTTP di Windows sotto WinUI).

use std::path::{Component, Path, PathBuf};

use url::Url;

/// Estensioni dei file che consideriamo musica quando esploriamo una cartella.
const ESTENSIONI_AUDIO: &[&str] = &["mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "wma"];
/// Estensioni delle playlist che sappiamo leggere.
const ESTENSIONI_PLAYLIST: &[&str] = &["m3u", "m3u8", "pls"];
/// Il foglio .cue: le tracce di un disco intero salvato in un solo file audio.
const ESTENSIONE_CUE: &str = "cue";

/// Un pezzo di un file audio, in secondi: le tracce di un .cue stanno tutte
/// nello stesso file. Senza `fine` si va fino in fondo al file.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tratto {
    pub inizio: f64,
    pub fine: Option<f64>,
}

/// Legge il contenuto di un indirizzo (file o rete); `None` se non ci riesce.
pub type Leggi<'a> = &'a dyn Fn(&str) -> Option<Vec<u8>>;

/// Una voce della playlist: un file locale o uno stream radio, sempre come URI.
#[derive(Clone, Debug, Default)]
pub struct Voce {
    /// Numero di serie, dato quando entra in playlist: resta suo anche se la sposti.
    pub id: u64,
    pub uri: String,
    pub nome: String,
    /// Durata in secondi scritta nella playlist di provenienza, se c'è.
    pub durata: Option<u64>,
    /// La playlist locale (.m3u/.pls) da cui arriva, se c'è: cestinando il brano
    /// ne togliamo anche la riga, se il file della playlist è scrivibile.
    pub origine: Option<PathBuf>,
    /// Per le tracce di un .cue: il pezzo del file da suonare.
    pub tratto: Option<Tratto>,
    /// Dai tag del file (o dal .cue), per le colonne della playlist.
    pub artista: Option<String>,
    pub album: Option<String>,
    pub numero: Option<u32>,
    pub titolo: Option<String>,
    pub anno: Option<u32>,
    /// In kbit/s.
    pub bitrate: Option<u32>,
    /// In byte: per le tracce di un .cue è quella del file di tutto il disco.
    pub dimensione: Option<u64>,
}

/// Quello che i tag di un file dicono del brano.
#[derive(Default)]
struct Tag {
    artista: Option<String>,
    album: Option<String>,
    numero: Option<u32>,
    titolo: Option<String>,
    anno: Option<u32>,
    durata: Option<u64>,
    bitrate: Option<u32>,
}

/// Legge i tag (ID3, Vorbis, MP4…) e la durata di un file audio locale.
fn leggi_tag(file: &Path) -> Tag {
    use lofty::file::{AudioFile, TaggedFileExt};
    use lofty::tag::Accessor;
    let Ok(letto) = lofty::read_from_path(file) else {
        return Tag::default();
    };
    let pieno = |s: Option<std::borrow::Cow<str>>| s.map(|s| s.trim().to_string()).filter(|s| !s.is_empty());
    let durata = Some(letto.properties().duration().as_secs()).filter(|s| *s > 0);
    let bitrate = letto.properties().audio_bitrate().filter(|b| *b > 0);
    match letto.primary_tag().or_else(|| letto.first_tag()) {
        Some(tag) => Tag {
            artista: pieno(tag.artist()),
            album: pieno(tag.album()),
            numero: tag.track(),
            titolo: pieno(tag.title()),
            anno: tag.date().map(|d| u32::from(d.year)).filter(|a| *a > 0),
            durata,
            bitrate,
        },
        None => Tag { durata, bitrate, ..Tag::default() },
    }
}

/// Senza tag: "01 - Titolo.mp3" dà numero e titolo.
fn numero_dal_nome(nome: &str) -> Option<(u32, String)> {
    let cifre: String = nome.chars().take_while(char::is_ascii_digit).collect();
    if cifre.is_empty() || cifre.len() > 3 {
        return None;
    }
    let resto = nome[cifre.len()..].trim_start_matches([' ', '-', '.', '_']).trim();
    if resto.is_empty() {
        return None;
    }
    Some((cifre.parse().ok()?, resto.to_string()))
}

impl Voce {
    /// Un file audio locale con quello che dicono i suoi tag.
    fn da_file(uri: &str) -> Voce {
        let mut voce = Voce {
            uri: uri.to_string(),
            nome: nome_da_uri(uri),
            ..Voce::default()
        };
        voce.completa_dai_tag();
        voce
    }

    /// Riempie colonne e durata dai tag, senza toccare quello che già c'è.
    /// Il nome diventa "Artista - Titolo" solo se veniva dal nome del file.
    fn completa_dai_tag(&mut self) {
        let Some(file) = percorso(&self.uri) else { return };
        let tag = leggi_tag(&file);
        // Il nome cambia solo se veniva dal nome del file e i tag hanno il titolo.
        let dal_nome = self.nome == nome_da_uri(&self.uri) && tag.titolo.is_some();
        if tag.titolo.is_none()
            && let Some((n, titolo)) = numero_dal_nome(&self.nome)
        {
            self.numero.get_or_insert(n);
            self.titolo.get_or_insert(titolo);
        }
        if self.durata.is_none() {
            self.durata = tag.durata;
        }
        self.dimensione = self.dimensione.or_else(|| std::fs::metadata(&file).ok().map(|m| m.len()));
        self.anno = self.anno.or(tag.anno);
        self.bitrate = self.bitrate.or(tag.bitrate);
        self.artista = self.artista.take().or(tag.artista);
        self.album = self.album.take().or(tag.album);
        self.numero = self.numero.or(tag.numero);
        self.titolo = self.titolo.take().or(tag.titolo);
        if dal_nome && let Some(titolo) = &self.titolo {
            self.nome = match &self.artista {
                Some(a) => format!("{a} - {titolo}"),
                None => titolo.clone(),
            };
        }
    }

    /// La colonna "Artista / album": "Artista – Album", o quello che si sa.
    pub fn artista_album(&self) -> String {
        match (&self.artista, &self.album) {
            (Some(a), Some(b)) => format!("{a} – {b}"),
            (Some(a), None) => a.clone(),
            (None, Some(b)) => b.clone(),
            (None, None) => String::new(),
        }
    }

    /// La colonna "Titolo": il titolo dei tag, altrimenti il nome.
    pub fn titolo_o_nome(&self) -> &str {
        self.titolo.as_deref().unwrap_or(&self.nome)
    }
}

/// Il percorso sul disco di un URI `file://`; `None` per gli indirizzi di rete.
pub fn percorso(uri: &str) -> Option<PathBuf> {
    Url::parse(uri)
        .ok()
        .filter(|u| u.scheme() == "file")
        .and_then(|u| u.to_file_path().ok())
}

/// L'URI `file://` di un percorso (reso assoluto e senza "." o "..").
pub fn uri_da_percorso(percorso: &Path) -> String {
    let assoluto = std::path::absolute(percorso).unwrap_or_else(|_| percorso.to_path_buf());
    let mut pulito = PathBuf::new();
    for parte in assoluto.components() {
        match parte {
            Component::CurDir => {}
            Component::ParentDir => {
                pulito.pop();
            }
            altro => pulito.push(altro),
        }
    }
    Url::from_file_path(&pulito)
        .map(String::from)
        .unwrap_or_else(|_| pulito.to_string_lossy().into_owned())
}

/// Un testo scritto o trascinato: un indirizzo ("http://…") oppure un percorso.
pub fn uri_da_testo(testo: &str) -> String {
    if testo.contains("://") {
        testo.to_string()
    } else {
        uri_da_percorso(Path::new(testo))
    }
}

/// Testo trascinato (per esempio un link da un browser): una voce per riga.
pub fn uri_da_righe(testo: &str) -> Vec<String> {
    testo
        .lines()
        .map(str::trim)
        .filter(|r| !r.is_empty() && !r.starts_with('#'))
        .map(uri_da_testo)
        .collect()
}

pub fn estensione(nome: &str) -> String {
    Path::new(nome.split(['?', '#']).next().unwrap_or(nome))
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Nome leggibile di una voce: per i file il nome senza estensione, per gli stream l'indirizzo.
/// Esercizio: leggere i tag dei file (crate `lofty`).
fn nome_da_uri(uri: &str) -> String {
    match percorso(uri) {
        Some(p) => p
            .file_stem()
            .map(|s| s.to_string_lossy().replace('_', " "))
            .unwrap_or_default(),
        None => uri.to_string(),
    }
}

/// Una voce scritta in una playlist ("album/01.mp3", "/musica/x.flac", "http://…")
/// diventa un URI: i percorsi relativi partono dalla playlist `base`.
fn risolvi_voce(base: &str, voce: &str) -> String {
    if voce.contains("://") {
        return voce.to_string();
    }
    if Path::new(voce).is_absolute() {
        return uri_da_percorso(Path::new(voce));
    }
    let relativa = voce.replace('\\', "/");
    match percorso(base) {
        Some(p) => match p.parent() {
            Some(cartella) => uri_da_percorso(&cartella.join(relativa)),
            None => uri_da_percorso(Path::new(&relativa)),
        },
        None => Url::parse(base)
            .and_then(|b| b.join(&relativa))
            .map(String::from)
            .unwrap_or(relativa),
    }
}

/// Legge una playlist (locale o online) e restituisce le sue voci.
fn leggi_playlist(uri: &str, leggi: Leggi) -> Vec<Voce> {
    let Some(byte) = leggi(uri) else {
        eprintln!("Impossibile leggere la playlist {uri}");
        return Vec::new();
    };
    let testo = String::from_utf8_lossy(&byte);
    // I file salvati da Windows possono iniziare con il "BOM": non fa parte del testo.
    let testo = testo.trim_start_matches('\u{feff}');
    let origine = percorso(uri);
    let voce = |uri: String, nome: String, durata: Option<u64>, tratto: Option<Tratto>| {
        let mut v = Voce {
            uri,
            nome,
            durata,
            origine: origine.clone(),
            tratto,
            ..Voce::default()
        };
        if tratto.is_none() {
            v.completa_dai_tag();
        }
        v
    };
    // Nelle playlist -1 (o 0) vuol dire "durata sconosciuta".
    let secondi = |t: &str| t.trim().parse::<u64>().ok().filter(|s| *s > 0);

    let mut voci = Vec::new();
    if estensione(uri) == "pls" {
        // Formato PLS: File1=..., Title1=...
        let mut titoli = std::collections::HashMap::new();
        let mut lunghezze = std::collections::HashMap::new();
        let mut indirizzi = Vec::new();
        for riga in testo.lines() {
            if let Some((chiave, valore)) = riga.trim().split_once('=') {
                let chiave = chiave.to_lowercase();
                if let Some(n) = chiave.strip_prefix("file") {
                    indirizzi.push((n.to_string(), valore.trim().to_string()));
                } else if let Some(n) = chiave.strip_prefix("title") {
                    titoli.insert(n.to_string(), valore.trim().to_string());
                } else if let Some(n) = chiave.strip_prefix("length") {
                    lunghezze.insert(n.to_string(), valore.trim().to_string());
                }
            }
        }
        for (n, indirizzo) in indirizzi {
            let u = risolvi_voce(uri, &indirizzo);
            let nome = titoli.remove(&n).unwrap_or_else(|| nome_da_uri(&u));
            let durata = lunghezze.get(&n).and_then(|t| secondi(t));
            voci.push(voce(u, nome, durata, None));
        }
    } else {
        // Formato M3U: una voce per riga; "#EXTINF:durata,Titolo" dà il nome alla riga dopo.
        // "#EXTVLCOPT:start-time=…" e "stop-time=…" (come in VLC) ne suonano solo un pezzo.
        let mut prossimo_nome: Option<String> = None;
        let mut prossima_durata: Option<u64> = None;
        let (mut inizio, mut fine): (Option<f64>, Option<f64>) = (None, None);
        for riga in testo.lines().map(str::trim) {
            if let Some(info) = riga.strip_prefix("#EXTINF:") {
                prossimo_nome = info.split_once(',').map(|(_, t)| t.trim().to_string());
                // "123" oppure "123 chiave=valore…" prima della virgola.
                prossima_durata = info.split([',', ' ']).next().and_then(|t| secondi(t));
            } else if let Some(opzione) = riga.strip_prefix("#EXTVLCOPT:") {
                if let Some((chiave, valore)) = opzione.split_once('=') {
                    let valore = valore.trim().parse::<f64>().ok().filter(|s| *s >= 0.0);
                    match chiave.trim() {
                        "start-time" => inizio = valore,
                        "stop-time" => fine = valore,
                        _ => {}
                    }
                }
            } else if !riga.is_empty() && !riga.starts_with('#') {
                let u = risolvi_voce(uri, riga);
                let nome = prossimo_nome.take().unwrap_or_else(|| nome_da_uri(&u));
                let tratto = (inizio.is_some() || fine.is_some()).then(|| Tratto {
                    inizio: inizio.unwrap_or(0.0),
                    fine,
                });
                (inizio, fine) = (None, None);
                voci.push(voce(u, nome, prossima_durata.take(), tratto));
            }
        }
    }
    voci
}

/// Il testo di un .cue: di solito UTF-8, ma quelli vecchi sono in Latin-1
/// (ogni byte è già il suo carattere).
fn testo_cue(byte: &[u8]) -> String {
    let testo = match std::str::from_utf8(byte) {
        Ok(t) => t.to_string(),
        Err(_) => byte.iter().map(|&b| char::from(b)).collect(),
    };
    testo.trim_start_matches('\u{feff}').to_string()
}

/// "mm:ss:ff" del .cue in secondi: i "frame" sono 75 al secondo, come sui CD.
fn tempo_cue(testo: &str) -> Option<f64> {
    let mut parti = testo.trim().split(':').map(|p| p.parse::<u32>().ok());
    let (m, s, f) = (parti.next()??, parti.next()??, parti.next()??);
    Some(f64::from(m) * 60.0 + f64::from(s) + f64::from(f) / 75.0)
}

/// Il valore di una riga del .cue: quello fra virgolette, oppure tutto il resto.
fn valore_cue(resto: &str) -> String {
    let resto = resto.trim();
    match resto.strip_prefix('"') {
        Some(dentro) => dentro.split('"').next().unwrap_or_default().to_string(),
        None => resto.to_string(),
    }
}

/// Il file audio nominato dal .cue. Spesso il .cue parla del .wav del CD ma
/// accanto c'è lo stesso disco convertito (.flac, .mp3…): prendiamo quello.
fn file_del_cue(cue: &str, nome: &str) -> String {
    let uri = risolvi_voce(cue, nome);
    let Some(p) = percorso(&uri) else { return uri };
    if p.is_file() {
        return uri;
    }
    ESTENSIONI_AUDIO
        .iter()
        .map(|est| p.with_extension(est))
        .find(|altro| altro.is_file())
        .map_or(uri, |altro| uri_da_percorso(&altro))
}

/// Legge un foglio .cue: ogni TRACK diventa una voce, dal suo INDEX 01
/// fino all'INDEX 01 della traccia dopo (o alla fine del file).
fn leggi_cue(uri: &str, leggi: Leggi) -> Vec<Voce> {
    let Some(byte) = leggi(uri) else {
        eprintln!("Impossibile leggere il foglio .cue {uri}");
        return Vec::new();
    };
    struct Traccia {
        numero: u32,
        titolo: Option<String>,
        esecutore: Option<String>,
        /// Il file e il punto dell'INDEX 01: il FILE può cambiare dopo il TRACK.
        inizio: Option<(String, f64)>,
    }
    let mut tracce: Vec<Traccia> = Vec::new();
    let (mut esecutore_disco, mut disco, mut file) = (None, None, None::<String>);
    let mut anno = None;
    for riga in testo_cue(&byte).lines() {
        let (comando, resto) = riga.trim().split_once(char::is_whitespace).unwrap_or((riga.trim(), ""));
        match comando.to_ascii_uppercase().as_str() {
            "FILE" => {
                // FILE "nome del file.flac" WAVE: l'ultima parola è il tipo.
                let resto = resto.trim();
                let nome = if resto.starts_with('"') {
                    valore_cue(resto)
                } else {
                    resto.rsplit_once(' ').map_or(resto, |(n, _)| n).to_string()
                };
                file = Some(file_del_cue(uri, &nome));
            }
            // REM DATE 1994
            "REM" => {
                if let Some(data) = resto.trim().strip_prefix("DATE") {
                    anno = valore_cue(data).get(..4).and_then(|a| a.parse::<u32>().ok());
                }
            }
            "TRACK" => tracce.push(Traccia {
                numero: resto.split_whitespace().next().and_then(|n| n.parse().ok()).unwrap_or(0),
                titolo: None,
                esecutore: None,
                inizio: None,
            }),
            "TITLE" => match tracce.last_mut() {
                Some(t) => t.titolo = Some(valore_cue(resto)),
                None => disco = Some(valore_cue(resto)).filter(|d| !d.is_empty()),
            },
            "PERFORMER" => match tracce.last_mut() {
                Some(t) => t.esecutore = Some(valore_cue(resto)),
                None => esecutore_disco = Some(valore_cue(resto)),
            },
            "INDEX" => {
                let mut parti = resto.split_whitespace();
                if parti.next().and_then(|n| n.parse::<u32>().ok()) == Some(1)
                    && let (Some(t), Some(f), Some(s)) =
                        (tracce.last_mut(), &file, parti.next().and_then(tempo_cue))
                {
                    t.inizio = Some((f.clone(), s));
                }
            }
            _ => {}
        }
    }
    let tracce: Vec<_> = tracce.into_iter().filter(|t| t.inizio.is_some()).collect();
    // Durata, bitrate e dimensione dei file (la durata serve per l'ultima traccia
    // di ognuno): li leggiamo una volta per file.
    let mut dati_file: std::collections::HashMap<String, (Option<u64>, Option<u32>, Option<u64>)> =
        std::collections::HashMap::new();
    let mut voci = Vec::new();
    for (i, traccia) in tracce.iter().enumerate() {
        let Some((file, inizio)) = &traccia.inizio else { continue };
        // Finisce dove comincia la prossima, se è nello stesso file.
        let fine = tracce
            .get(i + 1)
            .and_then(|dopo| dopo.inizio.as_ref())
            .filter(|(f, s)| f == file && s > inizio)
            .map(|(_, s)| *s);
        let titolo = traccia
            .titolo
            .clone()
            .filter(|t| !t.is_empty())
            .unwrap_or_else(|| format!("{} {:02}", nome_da_uri(file), traccia.numero));
        let artista = traccia
            .esecutore
            .clone()
            .or_else(|| esecutore_disco.clone())
            .filter(|e| !e.is_empty());
        let nome = match &artista {
            Some(e) => format!("{e} - {titolo}"),
            None => titolo.clone(),
        };
        let (durata_file, bitrate, dimensione) = *dati_file.entry(file.clone()).or_insert_with(|| {
            percorso(file).map_or((None, None, None), |p| {
                let tag = leggi_tag(&p);
                (tag.durata, tag.bitrate, std::fs::metadata(&p).ok().map(|m| m.len()))
            })
        });
        let durata = match fine {
            Some(f) => Some((f - inizio).round() as u64),
            None => durata_file.map(|d| (d as f64 - inizio).round() as u64),
        };
        voci.push(Voce {
            uri: file.clone(),
            nome,
            durata: durata.filter(|d| *d > 0),
            // Il .cue non va mai riscritto, e il file è di tutto il disco: niente origine.
            tratto: Some(Tratto { inizio: *inizio, fine }),
            artista,
            album: disco.clone(),
            numero: Some(traccia.numero).filter(|n| *n > 0),
            titolo: Some(titolo),
            anno,
            bitrate,
            dimensione,
            ..Voce::default()
        });
    }
    voci
}

/// Toglie da una playlist locale tutte le voci che puntano a `uri`.
/// Tocca il file solo se lo possiamo scrivere; altrimenti lo lascia com'è.
/// Restituisce `true` se il file è stato riscritto.
pub fn togli_da_playlist(playlist: &Path, uri: &str) -> bool {
    // Si può scrivere? Aprirlo in aggiunta non cambia nulla, ma fallisce se non abbiamo il permesso.
    if std::fs::OpenOptions::new()
        .append(true)
        .open(playlist)
        .is_err()
    {
        return false;
    }
    let Ok(testo) = std::fs::read_to_string(playlist) else {
        return false;
    };
    let base = uri_da_percorso(playlist);
    let punta_al_brano =
        |voce: &str| risolvi_voce(&base, voce.trim().trim_start_matches('\u{feff}')) == uri;
    let a_capo = if testo.contains("\r\n") { "\r\n" } else { "\n" };
    let righe: Vec<&str> = testo.lines().collect();

    let nuove: Vec<String> = if estensione(&playlist.to_string_lossy()) == "pls" {
        // PLS: togliamo FileN/TitleN/LengthN delle voci da eliminare e rinumeriamo il resto.
        let numero = |riga: &str, prefisso: &str| -> Option<String> {
            let (chiave, _) = riga.trim().split_once('=')?;
            let chiave = chiave.to_lowercase();
            let n = chiave.strip_prefix(prefisso)?;
            (!n.is_empty() && n.chars().all(|c| c.is_ascii_digit())).then(|| n.to_string())
        };
        let via: std::collections::HashSet<String> = righe
            .iter()
            .filter_map(|r| {
                let n = numero(r, "file")?;
                punta_al_brano(r.split_once('=')?.1).then_some(n)
            })
            .collect();
        if via.is_empty() {
            return false;
        }
        let mut restanti: Vec<String> = righe.iter().filter_map(|r| numero(r, "file")).collect();
        restanti.retain(|n| !via.contains(n));
        let nuovo_numero = |n: &str| restanti.iter().position(|x| x == n).map(|i| i + 1);
        righe
            .iter()
            .filter_map(|r| {
                for prefisso in ["file", "title", "length"] {
                    if let Some(n) = numero(r, prefisso) {
                        let nuovo = nuovo_numero(&n)?;
                        let (chiave, valore) = r.trim().split_once('=')?;
                        let nome = &chiave[..prefisso.len()];
                        return Some(format!("{nome}{nuovo}={valore}"));
                    }
                }
                if r.trim().to_lowercase().starts_with("numberofentries=") {
                    return Some(format!("NumberOfEntries={}", restanti.len()));
                }
                Some(r.to_string())
            })
            .collect()
    } else {
        // M3U: togliamo la riga della voce e la sua "#EXTINF" subito prima.
        let mut via = vec![false; righe.len()];
        let mut ultima_extinf: Option<usize> = None;
        for (i, riga) in righe.iter().enumerate() {
            let r = riga.trim();
            if r.starts_with("#EXTINF:") {
                ultima_extinf = Some(i);
            } else if !r.is_empty() && !r.starts_with('#') {
                if punta_al_brano(r) {
                    via[i] = true;
                    if let Some(e) = ultima_extinf {
                        via[e] = true;
                    }
                }
                ultima_extinf = None;
            }
        }
        if !via.contains(&true) {
            return false;
        }
        righe
            .iter()
            .zip(via)
            .filter(|(_, togli)| !togli)
            .map(|(r, _)| r.to_string())
            .collect()
    };

    let mut risultato = nuove.join(a_capo);
    if testo.ends_with('\n') {
        risultato.push_str(a_capo);
    }
    match std::fs::write(playlist, risultato) {
        Ok(()) => true,
        Err(e) => {
            eprintln!(
                "Impossibile aggiornare la playlist {}: {e}",
                playlist.display()
            );
            false
        }
    }
}

/// Trasforma un file, una cartella o una playlist in voci da suonare.
/// Le cartelle vengono esplorate (sottocartelle comprese) in ordine alfabetico.
pub fn raccogli(uri: &str, leggi: Leggi, risultato: &mut Vec<Voce>) {
    match percorso(uri) {
        Some(cartella) if cartella.is_dir() => esplora(&cartella, leggi, risultato),
        _ => raccogli_file(uri, leggi, risultato),
    }
}

/// Il tipo di ogni voce arriva già con l'elenco della cartella: non lo chiediamo
/// file per file, che su un disco di rete richiede minuti.
fn esplora(cartella: &Path, leggi: Leggi, risultato: &mut Vec<Voce>) {
    let Ok(voci) = std::fs::read_dir(cartella) else {
        return;
    };
    let mut figli: Vec<(PathBuf, bool)> = voci
        .filter_map(Result::ok)
        .map(|v| {
            let percorso = v.path();
            // Per i collegamenti serve guardare dove portano.
            let e_cartella = v
                .file_type()
                .is_ok_and(|t| t.is_dir() || (t.is_symlink() && percorso.is_dir()));
            (percorso, e_cartella)
        })
        .collect();
    figli.sort();
    // Un disco con il suo .cue: suoniamo le tracce del .cue, non il file intero.
    let mut dai_cue = std::collections::HashMap::new();
    for (figlio, e_cartella) in &figli {
        if !e_cartella && estensione(&figlio.to_string_lossy()) == ESTENSIONE_CUE {
            dai_cue.insert(figlio.clone(), leggi_cue(&uri_da_percorso(figlio), leggi));
        }
    }
    let nei_cue: std::collections::HashSet<String> =
        dai_cue.values().flatten().map(|v| v.uri.clone()).collect();
    for (figlio, e_cartella) in figli {
        if e_cartella {
            esplora(&figlio, leggi, risultato);
        } else if let Some(tracce) = dai_cue.remove(&figlio) {
            risultato.extend(tracce);
        } else {
            let uri = uri_da_percorso(&figlio);
            if !nei_cue.contains(&uri) {
                raccogli_file(&uri, leggi, risultato);
            }
        }
    }
}

fn raccogli_file(uri: &str, leggi: Leggi, risultato: &mut Vec<Voce>) {
    let est = estensione(uri);
    if ESTENSIONI_PLAYLIST.contains(&est.as_str()) {
        risultato.extend(leggi_playlist(uri, leggi));
    } else if est == ESTENSIONE_CUE {
        risultato.extend(leggi_cue(uri, leggi));
    } else if percorso(uri).is_none() {
        // L'indirizzo di uno stream.
        risultato.push(Voce {
            uri: uri.to_string(),
            nome: nome_da_uri(uri),
            ..Voce::default()
        });
    } else if ESTENSIONI_AUDIO.contains(&est.as_str()) {
        risultato.push(Voce::da_file(uri));
    }
}

#[cfg(test)]
mod test {
    use super::*;

    fn dal_disco(uri: &str) -> Option<Vec<u8>> {
        std::fs::read(percorso(uri)?).ok()
    }

    fn cartella(nome: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rustabile-test-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(d.join("album")).unwrap();
        for f in [
            "album/02 - Due.flac",
            "album/01 - Uno.mp3",
            "album/note.txt",
        ] {
            std::fs::write(d.join(f), b"").unwrap();
        }
        d
    }

    fn voci_di(p: &Path) -> Vec<Voce> {
        let mut voci = Vec::new();
        raccogli(&uri_da_percorso(p), &dal_disco, &mut voci);
        voci
    }

    #[test]
    fn cartella_in_ordine_senza_file_non_audio() {
        let d = cartella("cartella");
        let voci = voci_di(&d.join("album"));
        let nomi: Vec<_> = voci.iter().map(|v| v.nome.as_str()).collect();
        assert_eq!(nomi, ["01 - Uno", "02 - Due"]);
        // File senza tag: numero e titolo dal nome.
        assert_eq!((voci[1].numero, voci[1].titolo_o_nome()), (Some(2), "Due"));
    }

    #[test]
    fn m3u_con_titoli_percorsi_relativi_e_radio() {
        let d = cartella("m3u");
        std::fs::write(
            d.join("lista.m3u"),
            "\u{feff}#EXTM3U\n#EXTINF:123,Artista - Primo\nalbum/01 - Uno.mp3\n\nalbum\\02 - Due.flac\n#EXTINF:-1,Radio di prova\nhttp://radio.example/stream\n",
        )
        .unwrap();
        let voci = voci_di(&d.join("lista.m3u"));
        assert_eq!(voci.len(), 3);
        assert_eq!(voci[0].nome, "Artista - Primo");
        assert_eq!(voci[0].durata, Some(123));
        assert_eq!(voci[1].durata, None);
        assert_eq!(voci[2].durata, None);
        assert!(voci[0].uri.ends_with("album/01%20-%20Uno.mp3"));
        assert_eq!(voci[1].nome, "02 - Due");
        assert!(percorso(&voci[1].uri).unwrap().is_file());
        assert_eq!(voci[2].nome, "Radio di prova");
        assert_eq!(voci[2].uri, "http://radio.example/stream");
    }

    #[test]
    fn pls_con_titoli() {
        let d = cartella("pls");
        std::fs::write(
            d.join("radio.pls"),
            "[playlist]\nFile1=http://radio.example/a\nTitle1=Radio A\nFile2=http://radio.example/b\nNumberOfEntries=2\n",
        )
        .unwrap();
        let voci = voci_di(&d.join("radio.pls"));
        assert_eq!(voci.len(), 2);
        assert_eq!(voci[0].nome, "Radio A");
        assert_eq!(voci[1].uri, "http://radio.example/b");
    }

    #[test]
    fn playlist_in_rete_con_voci_relative() {
        let rete = |_: &str| Some(b"brani/a.mp3\n".to_vec());
        let mut voci = Vec::new();
        raccogli("http://radio.example/x/lista.m3u", &rete, &mut voci);
        assert_eq!(voci[0].uri, "http://radio.example/x/brani/a.mp3");
    }

    fn uri(d: &Path, nome: &str) -> String {
        uri_da_percorso(&d.join(nome))
    }

    #[test]
    fn m3u_toglie_voce_e_extinf() {
        let d = cartella("togli-m3u");
        let lista = d.join("lista.m3u");
        std::fs::write(
            &lista,
            "#EXTM3U\n#EXTINF:100,Uno\n01 Uno.mp3\n#EXTINF:200,Due\n02 Due.flac\nhttp://radio.example/x\n",
        )
        .unwrap();
        assert!(togli_da_playlist(&lista, &uri(&d, "02 Due.flac")));
        assert_eq!(
            std::fs::read_to_string(&lista).unwrap(),
            "#EXTM3U\n#EXTINF:100,Uno\n01 Uno.mp3\nhttp://radio.example/x\n"
        );
        // Una voce che non c'è: il file non cambia.
        assert!(!togli_da_playlist(&lista, &uri(&d, "99 Nessuno.mp3")));
    }

    #[test]
    fn pls_toglie_e_rinumera() {
        let d = cartella("togli-pls");
        let lista = d.join("lista.pls");
        std::fs::write(
            &lista,
            "[playlist]\r\nFile1=a.mp3\r\nTitle1=A\r\nFile2=b.mp3\r\nTitle2=B\r\nLength2=10\r\nFile3=c.mp3\r\nTitle3=C\r\nNumberOfEntries=3\r\nVersion=2\r\n",
        )
        .unwrap();
        assert!(togli_da_playlist(&lista, &uri(&d, "b.mp3")));
        assert_eq!(
            std::fs::read_to_string(&lista).unwrap(),
            "[playlist]\r\nFile1=a.mp3\r\nTitle1=A\r\nFile2=c.mp3\r\nTitle2=C\r\nNumberOfEntries=2\r\nVersion=2\r\n"
        );
    }

    #[test]
    fn cue_con_tracce_esecutori_e_file_convertito() {
        let d = cartella("cue");
        // Il .cue parla del .wav, ma accanto c'è il .flac; testo in Latin-1.
        std::fs::write(d.join("album/Disco.flac"), b"").unwrap();
        let mut testo = b"REM GENRE Rock\r\nPERFORMER \"Gruppo\"\r\nTITLE \"Il disco\"\r\nFILE \"Disco.wav\" WAVE\r\n  TRACK 01 AUDIO\r\n    TITLE \"Prima\"\r\n    INDEX 01 00:00:00\r\n  TRACK 02 AUDIO\r\n    TITLE \"Citt".to_vec();
        testo.push(0xE0); // "à" in Latin-1
        testo.extend_from_slice(b"\"\r\n    PERFORMER \"Ospite\"\r\n    INDEX 00 03:58:00\r\n    INDEX 01 04:00:37\r\n  TRACK 03 AUDIO\r\n    INDEX 01 07:30:00\r\n");
        std::fs::write(d.join("album/Disco.cue"), testo).unwrap();
        let voci = voci_di(&d.join("album/Disco.cue"));
        let nomi: Vec<_> = voci.iter().map(|v| v.nome.as_str()).collect();
        assert_eq!(nomi, ["Gruppo - Prima", "Ospite - Città", "Gruppo - Disco 03"]);
        assert_eq!(voci[1].artista_album(), "Ospite – Il disco");
        assert_eq!((voci[1].numero, voci[1].titolo_o_nome()), (Some(2), "Città"));
        assert_eq!(voci[0].anno, None);
        assert!(voci.iter().all(|v| v.uri.ends_with("album/Disco.flac") && v.origine.is_none()));
        assert_eq!(voci[0].tratto, Some(Tratto { inizio: 0.0, fine: Some(240.0 + 37.0 / 75.0) }));
        assert_eq!(voci[1].durata, Some(210));
        assert_eq!(voci[2].tratto, Some(Tratto { inizio: 450.0, fine: None }));
        assert_eq!(voci[2].durata, None);
    }

    #[test]
    fn cartella_con_cue_non_ripete_il_file_intero() {
        let d = cartella("cue-cartella");
        std::fs::write(d.join("album/Disco.flac"), b"").unwrap();
        std::fs::write(
            d.join("album/Disco.cue"),
            "FILE \"Disco.flac\" WAVE\n TRACK 01 AUDIO\n  INDEX 01 00:00:00\n TRACK 02 AUDIO\n  INDEX 01 01:00:00\n",
        )
        .unwrap();
        let voci = voci_di(&d.join("album"));
        let nomi: Vec<_> = voci.iter().map(|v| v.nome.as_str()).collect();
        assert_eq!(nomi, ["01 - Uno", "02 - Due", "Disco 01", "Disco 02"]);
    }

    #[test]
    fn m3u_con_pezzi_alla_vlc() {
        let d = cartella("m3u-pezzi");
        std::fs::write(
            d.join("lista.m3u"),
            "#EXTM3U\n#EXTINF:60,Uno\n#EXTVLCOPT:start-time=30.5\n#EXTVLCOPT:stop-time=90.5\nalbum/01 - Uno.mp3\nalbum/02 - Due.flac\n",
        )
        .unwrap();
        let voci = voci_di(&d.join("lista.m3u"));
        assert_eq!(voci[0].tratto, Some(Tratto { inizio: 30.5, fine: Some(90.5) }));
        assert_eq!(voci[1].tratto, None);
    }

    #[test]
    fn sola_lettura_resta_com_e() {
        let d = cartella("solalettura");
        let lista = d.join("lista.m3u");
        // Può restare, in sola lettura, da un giro precedente.
        std::fs::write(&lista, "01 Uno.mp3\n").unwrap();
        let mut permessi = std::fs::metadata(&lista).unwrap().permissions();
        permessi.set_readonly(true);
        std::fs::set_permissions(&lista, permessi).unwrap();
        assert!(!togli_da_playlist(&lista, &uri(&d, "01 Uno.mp3")));
        assert_eq!(std::fs::read_to_string(&lista).unwrap(), "01 Uno.mp3\n");
    }
}

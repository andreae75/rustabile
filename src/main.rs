//! Rustabile: un mini lettore musicale per GNOME, in Rust.
//!
//! GTK4 per la finestra, GStreamer (`playbin`) per l'audio.
//! - Trascina file, cartelle o playlist (.m3u, .m3u8, .pls) nella finestra.
//! - Il pulsante "radio" accetta l'indirizzo di uno stream o di una playlist online.

use std::cell::RefCell;
use std::path::Path;
use std::rc::Rc;
use std::time::Duration;

mod durate;
mod info;
mod lingua;
mod ordine;
mod salta;
mod sessione;
mod vumeter;

use gst::prelude::*;
use gtk::prelude::*;
use gtk::{gdk, gio, glib};
use lingua::{Testo, t};

const APP_ID: &str = "io.github.andreae75.Rustabile";

/// Estensioni dei file che consideriamo musica quando esploriamo una cartella.
const ESTENSIONI_AUDIO: &[&str] = &["mp3", "flac", "ogg", "opus", "m4a", "aac", "wav", "wma"];
/// Estensioni delle playlist che sappiamo leggere.
const ESTENSIONI_PLAYLIST: &[&str] = &["m3u", "m3u8", "pls"];

/// Una voce della playlist: un file locale o uno stream radio, sempre come URI.
struct Voce {
    /// Numero di serie, dato quando entra in playlist: resta suo anche se la sposti.
    id: u64,
    uri: String,
    nome: String,
    /// Durata in secondi scritta nella playlist di provenienza, se c'è.
    durata: Option<u64>,
    /// La playlist locale (.m3u/.pls) da cui arriva, se c'è: cestinando il brano
    /// ne togliamo anche la riga, se il file della playlist è scrivibile.
    origine: Option<std::path::PathBuf>,
}

/// Tutto lo stato del lettore: il motore audio, la playlist e i widget da aggiornare.
///
/// Sta dentro un `Rc<RefCell<Stato>>` perché lo condividono tutte le callback
/// (pulsanti, timer, messaggi di GStreamer): `Rc` per avere più proprietari,
/// `RefCell` per poterlo modificare anche se la callback ne ha solo un riferimento.
struct Stato {
    playbin: gst::Element,
    playlist: Vec<Voce>,
    corrente: Option<usize>,
    titolo: gtk::Label,
    tempo: gtk::Label,
    barra: gtk::Scale,
    pulsante_play: gtk::Button,
    volume: gtk::Scale,
    /// Riga piccola con formato e qualità: "FLAC · 16 bit · 44,1 kHz · stereo · 912 kbps".
    dettagli: gtk::Label,
    /// Le due barre dei livelli, sinistro e destro.
    vu: vumeter::VuMeter,
    giro: ordine::Giro,
    prossimo_id: u64,
    /// Errori di riproduzione di fila: con "ripeti" evitano di girare a vuoto.
    errori: usize,
    /// Il brano e il secondo da cui ripartire, finché non si preme play.
    riprendi: Option<(usize, u64)>,
    /// Il secondo a cui saltare appena il brano è pronto.
    salta_a: Option<u64>,
    qualita: Qualita,
    impostazioni: Impostazioni,
    /// Il pannello playlist: una griglia (numero, titolo, durata) su questo elenco.
    elenco: gio::ListStore,
    vista: gtk::ColumnView,
    segno: Rc<Segno>,
    /// Fino a quando la riga piccola mostra un avviso invece dei dettagli.
    avviso_fino: Option<std::time::Instant>,
    conteggio: gtk::Label,
    /// Finché esiste, GStreamer ci consegna i suoi messaggi (fine brano, errori, tag).
    _guardia_bus: Option<gst::bus::BusWatchGuard>,
}

/// Quello che sappiamo del brano in corso: arriva a pezzi, dai tag e dal decoder.
#[derive(Default)]
struct Qualita {
    /// Nome del codec dai tag ("Free Lossless Audio Codec (FLAC)").
    codec: Option<String>,
    /// Bitrate in bit/s dai tag (MP3 e radio di solito lo dichiarano).
    bitrate: Option<u32>,
    /// Dimensione del file locale, per stimare il bitrate se i tag non lo dicono.
    dimensione: Option<u64>,
    /// Estensione, come ripiego per il nome del formato.
    estensione: String,
    /// Vero per gli stream (radio): cambia come mostriamo titolo e stazione.
    radio: bool,
    /// Nome della stazione, se la radio lo trasmette (tag "organization", da icy-name).
    stazione: Option<String>,
    /// Brano in onda, se la radio lo trasmette (tag "title", da StreamTitle).
    in_onda: Option<String>,
}

impl Qualita {
    /// "Free Lossless Audio Codec (FLAC)" → "FLAC"; altrimenti il nome così com'è.
    fn formato(&self) -> String {
        if let Some(codec) = &self.codec {
            if let (Some(a), Some(b)) = (codec.rfind('('), codec.rfind(')')) {
                if a < b {
                    return codec[a + 1..b].to_string();
                }
            }
            return codec.clone();
        }
        self.estensione.to_uppercase()
    }

    fn senza_perdita(&self) -> bool {
        let f = self.formato().to_uppercase();
        ["FLAC", "WAV", "PCM", "ALAC", "APE", "WAVPACK"]
            .iter()
            .any(|x| f.contains(x))
    }
}

/// Le preferenze, salvate in `~/.config/rustabile/impostazioni.ini`
/// con il `KeyFile` di GLib (lo stesso formato dei file .desktop).
struct Impostazioni {
    /// Trascinando file nella finestra: suonano subito (vero) o vanno in coda (falso).
    trascina_suona: bool,
    /// Il pannello playlist era aperto all'ultima chiusura.
    mostra_playlist: bool,
    casuale: bool,
    ripeti: bool,
    /// Alla riapertura ritrovare playlist, brano e punto.
    riprendi: bool,
    /// Lingua dell'interfaccia: "auto" (quella del desktop) o "it", "en", "de", "es", "fr", "pt".
    lingua: String,
    volume: f64,
}

impl Impostazioni {
    const GRUPPO: &str = "Rustabile";

    fn percorso() -> std::path::PathBuf {
        glib::user_config_dir()
            .join("rustabile")
            .join("impostazioni.ini")
    }

    fn carica() -> Self {
        let kf = glib::KeyFile::new();
        let _ = kf.load_from_file(Self::percorso(), glib::KeyFileFlags::NONE);
        Impostazioni {
            trascina_suona: kf.boolean(Self::GRUPPO, "trascina_suona").unwrap_or(true),
            mostra_playlist: kf.boolean(Self::GRUPPO, "mostra_playlist").unwrap_or(false),
            casuale: kf.boolean(Self::GRUPPO, "casuale").unwrap_or(false),
            ripeti: kf.boolean(Self::GRUPPO, "ripeti").unwrap_or(false),
            riprendi: kf.boolean(Self::GRUPPO, "riprendi").unwrap_or(true),
            lingua: kf
                .string(Self::GRUPPO, "lingua")
                .map(|s| s.to_string())
                .unwrap_or_else(|_| "auto".into()),
            volume: kf.double(Self::GRUPPO, "volume").unwrap_or(0.8),
        }
    }

    fn salva(&self) {
        let kf = glib::KeyFile::new();
        kf.set_boolean(Self::GRUPPO, "trascina_suona", self.trascina_suona);
        kf.set_boolean(Self::GRUPPO, "mostra_playlist", self.mostra_playlist);
        kf.set_boolean(Self::GRUPPO, "casuale", self.casuale);
        kf.set_boolean(Self::GRUPPO, "ripeti", self.ripeti);
        kf.set_boolean(Self::GRUPPO, "riprendi", self.riprendi);
        kf.set_string(Self::GRUPPO, "lingua", &self.lingua);
        kf.set_double(Self::GRUPPO, "volume", self.volume);
        let percorso = Self::percorso();
        if let Some(cartella) = percorso.parent() {
            let _ = std::fs::create_dir_all(cartella);
        }
        if let Err(e) = kf.save_to_file(&percorso) {
            eprintln!("Impossibile salvare le impostazioni: {e}");
        }
    }
}

/// "44100" → "44,1 kHz", "96000" → "96 kHz".
fn khz(hz: i32) -> String {
    let k = hz as f64 / 1000.0;
    if k.fract() == 0.0 {
        format!("{k:.0} kHz")
    } else {
        format!("{k:.1} kHz").replace('.', ",")
    }
}

fn canali(n: i32) -> String {
    match n {
        1 => t(Testo::Mono).into(),
        2 => t(Testo::Stereo).into(),
        n => lingua::canali_n(n),
    }
}

/// Bit per campione dal formato audio decodificato ("S16LE" → 16, "S24_32LE" → 24).
fn bit(formato: &str) -> Option<u32> {
    let cifre: String = formato
        .chars()
        .skip(1)
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if formato.starts_with('S') || formato.starts_with('U') {
        cifre.parse().ok()
    } else {
        None
    }
}

impl Stato {
    /// Fa partire la voce numero `indice` della playlist.
    fn suona(&mut self, indice: usize) {
        let Some(voce) = self.playlist.get(indice) else {
            return;
        };
        self.riprendi = None;
        self.salta_a = None;
        self.giro.segna(voce.id);
        let _ = self.playbin.set_state(gst::State::Null);
        self.vu.dimentica();
        self.playbin.set_property("uri", voce.uri.as_str());
        let _ = self.playbin.set_state(gst::State::Playing);

        let file = gio::File::for_uri(&voce.uri);
        self.qualita = Qualita {
            dimensione: file
                .path()
                .and_then(|p| std::fs::metadata(p).ok())
                .map(|m| m.len()),
            estensione: estensione(&voce.uri),
            radio: file.path().is_none(),
            ..Default::default()
        };
        self.dettagli.set_label("");
        // Con una radio non si può andare avanti e indietro: barra grigia da subito.
        self.barra.set_sensitive(!self.qualita.radio);
        self.barra.set_value(0.0);

        let precedente = self.corrente.replace(indice);
        self.titolo
            .set_label(&format!("{}. {}", indice + 1, voce.nome));
        self.pulsante_play
            .set_icon_name("media-playback-pause-symbolic");

        // Nel pannello: togli il segno dal brano di prima, mettilo a quello nuovo.
        self.segno.corrente.set(Some(indice as u32));
        if let Some(p) = precedente {
            self.aggiorna_riga(p);
        }
        self.aggiorna_riga(indice);
        // Scorri l'elenco solo se il brano non è già a vista (per esempio col "avanti"
        // automatico): se l'hai appena cliccato, l'elenco deve restare fermo.
        if !self.segno.numeri.borrow().contains_key(&(indice as u32)) {
            self.vista
                .scroll_to(indice as u32, None, gtk::ListScrollFlags::NONE, None);
        }
    }

    /// Le righe della griglia per le voci dalla numero `da` in poi.
    fn righe(&self, da: usize) -> Vec<glib::BoxedAnyObject> {
        self.playlist[da..]
            .iter()
            .map(|v| {
                glib::BoxedAnyObject::new(Riga {
                    uri: v.uri.clone(),
                    nome: v.nome.clone(),
                })
            })
            .collect()
    }

    /// Aggiorna il segno ▶ di una riga cambiando solo il testo della sua etichetta.
    /// Non tocchiamo l'elenco: sostituire un elemento farebbe ricreare la riga
    /// alla griglia, che perde il punto in cui eri e fa saltare la lista.
    fn aggiorna_riga(&self, i: usize) {
        let etichetta = self
            .segno
            .numeri
            .borrow()
            .get(&(i as u32))
            .and_then(|w| w.upgrade());
        if let Some(etichetta) = etichetta {
            etichetta.set_label(&numero_o_segno(
                i as u32,
                self.segno.corrente.get() == Some(i as u32),
            ));
        }
    }

    /// Aggiunge voci in fondo alla playlist (e al pannello), senza farle partire.
    fn estendi(&mut self, nuove: Vec<Voce>) {
        let prima = self.playlist.len();
        let mut nuove = nuove;
        for voce in &mut nuove {
            self.prossimo_id += 1;
            voce.id = self.prossimo_id;
        }
        for voce in &nuove {
            if let Some(secondi) = voce.durata {
                self.segno.durate.imposta(&voce.uri, secondi);
            }
        }
        self.playlist.extend(nuove);
        self.elenco.splice(prima as u32, 0, &self.righe(prima));
        self.aggiorna_conteggio();
    }

    fn aggiorna_conteggio(&self) {
        let n = self.playlist.len();
        self.conteggio.set_label(&lingua::brani(n));
    }

    /// Alza o abbassa il volume; il cursore aggiorna da solo il motore audio.
    fn cambia_volume(&mut self, di: f64) {
        self.volume
            .set_value((self.volume.value() + di).clamp(0.0, 1.0));
    }

    fn sta_suonando(&self) -> bool {
        let (_, stato, _) = self.playbin.state(gst::ClockTime::ZERO);
        stato == gst::State::Playing
    }

    fn play_pausa(&mut self) {
        // Si riparte da dove si era rimasti alla chiusura.
        if let Some((i, secondi)) = self.riprendi.take() {
            self.corrente = None;
            self.suona(i);
            self.salta_a = (secondi > 0).then_some(secondi);
            return;
        }
        match self.corrente {
            None if !self.playlist.is_empty() => {
                self.giro.ricomincia();
                self.suona(0);
            }
            None => {}
            Some(_) if self.sta_suonando() => {
                let _ = self.playbin.set_state(gst::State::Paused);
                self.pulsante_play
                    .set_icon_name("media-playback-start-symbolic");
            }
            Some(_) => {
                let _ = self.playbin.set_state(gst::State::Playing);
                self.pulsante_play
                    .set_icon_name("media-playback-pause-symbolic");
            }
        }
    }

    fn ferma(&mut self) {
        let _ = self.playbin.set_state(gst::State::Null);
        self.vu.dimentica();
        self.pulsante_play
            .set_icon_name("media-playback-start-symbolic");
        self.barra.set_value(0.0);
        self.tempo.set_label("00:00");
    }

    /// Il brano che segue, secondo "casuale" e "ripeti".
    fn successivo(&mut self, da: Option<usize>) -> Option<usize> {
        let ids: Vec<u64> = self.playlist.iter().map(|v| v.id).collect();
        self.giro.avanti(
            &ids,
            da,
            self.impostazioni.casuale,
            self.impostazioni.ripeti,
            |n| glib::random_int_range(0, n as i32) as usize,
        )
    }

    fn avanti(&mut self) {
        let Some(i) = self.corrente else { return };
        let id = self.playlist.get(i).map(|v| v.id);
        match self.successivo(Some(i)) {
            Some(dopo) => {
                if let Some(id) = id {
                    self.giro.ricorda(id);
                }
                self.suona(dopo);
            }
            // Fine della playlist: ci fermiamo e ripartiamo dall'inizio al prossimo play.
            None => {
                self.ferma();
                self.riprendi = None;
                self.corrente = None;
                self.segno.corrente.set(None);
                self.aggiorna_riga(i);
            }
        }
    }

    /// Un brano che non parte si salta; se non ne parte nessuno, ci si ferma.
    fn errore(&mut self) {
        self.errori += 1;
        if self.errori >= self.playlist.len() {
            self.errori = 0;
            self.ferma();
        } else {
            self.avanti();
        }
    }

    /// Come nei vecchi lettori: se il brano è avanti più di 3 secondi ricomincia,
    /// altrimenti torna al brano precedente.
    fn indietro(&mut self) {
        let Some(i) = self.corrente else { return };
        let posizione = self.playbin.query_position::<gst::ClockTime>();
        if posizione.is_some_and(|p| p.seconds() > 3) {
            self.vai_a(0.0);
            return;
        }
        let ids: Vec<u64> = self.playlist.iter().map(|v| v.id).collect();
        match self
            .giro
            .indietro(&ids, i, self.impostazioni.casuale, self.impostazioni.ripeti)
        {
            Some(prima) => self.suona(prima),
            None => self.vai_a(0.0),
        }
    }

    fn vai_a(&self, secondi: f64) {
        self.vu.dimentica();
        let destinazione = gst::ClockTime::from_mseconds((secondi * 1000.0) as u64);
        let _ = self.playbin.seek_simple(
            gst::SeekFlags::FLUSH | gst::SeekFlags::KEY_UNIT,
            destinazione,
        );
    }

    /// Aggiunge voci in fondo alla playlist e fa partire subito la prima nuova.
    fn aggiungi_e_suona(&mut self, nuove: Vec<Voce>) {
        let prima_nuova = self.playlist.len();
        self.estendi(nuove);
        if prima_nuova < self.playlist.len() {
            self.suona(prima_nuova);
        }
    }

    /// Riscrive le righe da `da` a `a` (escluso) senza far saltare lo scorrimento.
    fn ridisegna(&self, da: usize, quante_prima: usize, a: usize) {
        let scorrimento = self.vista.vadjustment();
        let dove = scorrimento.as_ref().map(|s| s.value());
        let righe = self.righe(da);
        self.elenco
            .splice(da as u32, quante_prima as u32, &righe[..a - da]);
        if let (Some(s), Some(dove)) = (scorrimento, dove) {
            glib::idle_add_local_once(move || s.set_value(dove));
        }
    }

    /// Il numero davanti al titolo nel display segue il brano se cambia posto.
    fn rinumera_titolo(&self) {
        let Some(i) = self.corrente else { return };
        let testo = self.titolo.label();
        if let Some((_, nome)) = testo.split_once(". ") {
            self.titolo.set_label(&format!("{}. {nome}", i + 1));
        }
    }

    /// Toglie la voce `i` da playlist e griglia (il file non si tocca).
    /// Non decide cosa suonare: se era quella in corso, `corrente` resta vuoto.
    fn rimuovi_voce(&mut self, i: usize) {
        let prima = self.playlist.len();
        self.playlist.remove(i);
        self.corrente = match self.corrente {
            Some(c) if c == i => None,
            Some(c) if c > i => Some(c - 1),
            altro => altro,
        };
        self.segno.corrente.set(self.corrente.map(|c| c as u32));
        // Le righe dopo quella tolta cambiano numero: le riscriviamo tutte.
        self.ridisegna(i, prima - i, self.playlist.len());
        self.aggiorna_conteggio();
        self.rinumera_titolo();
    }

    /// Dopo aver tolto il brano in corso (era in `i`) si passa al successivo.
    fn dopo_la_rimozione(&mut self, i: usize) {
        let dopo = if self.impostazioni.casuale {
            self.successivo(None)
        } else if i < self.playlist.len() {
            Some(i)
        } else if self.impostazioni.ripeti && !self.playlist.is_empty() {
            Some(0)
        } else {
            None
        };
        match dopo {
            Some(dopo) => self.suona(dopo),
            None => {
                self.ferma();
                self.titolo.set_label(t(Testo::TrascinaQui));
                self.dettagli.set_label("");
            }
        }
    }

    /// "Togli dalla playlist" del tasto destro.
    fn togli(&mut self, i: usize) {
        if i >= self.playlist.len() {
            return;
        }
        let era_corrente = self.corrente == Some(i);
        let suonava = era_corrente && self.sta_suonando();
        if era_corrente {
            self.riprendi = None;
        }
        self.rimuovi_voce(i);
        if let Some((r, _)) = &mut self.riprendi {
            if *r > i {
                *r -= 1;
            }
        }
        if suonava {
            self.dopo_la_rimozione(i);
        } else if era_corrente {
            self.ferma();
            self.titolo.set_label(t(Testo::TrascinaQui));
            self.dettagli.set_label("");
        }
    }

    /// Trascinando una riga: la voce `da` va al posto della voce `a`.
    fn sposta(&mut self, da: usize, a: usize) {
        let n = self.playlist.len();
        if da == a || da >= n || a >= n {
            return;
        }
        let id = |i: Option<usize>| i.and_then(|i| self.playlist.get(i)).map(|v| v.id);
        let corrente = id(self.corrente);
        let da_riprendere = id(self.riprendi.map(|(i, _)| i));
        let voce = self.playlist.remove(da);
        self.playlist.insert(a, voce);
        let posto =
            |id: Option<u64>| id.and_then(|id| self.playlist.iter().position(|v| v.id == id));
        self.corrente = posto(corrente);
        if let (Some(i), Some((r, _))) = (posto(da_riprendere), &mut self.riprendi) {
            *r = i;
        }
        self.segno.corrente.set(self.corrente.map(|c| c as u32));
        let (primo, ultimo) = (da.min(a), da.max(a));
        self.ridisegna(primo, ultimo - primo + 1, ultimo + 1);
        self.rinumera_titolo();
    }

    /// Salva playlist, brano e punto per la prossima volta.
    fn salva_sessione(&self) {
        if !self.impostazioni.riprendi {
            return;
        }
        let secondi = match self.riprendi {
            Some((_, s)) => s,
            None if self.qualita.radio => 0,
            None => self
                .playbin
                .query_position::<gst::ClockTime>()
                .map_or(0, |p| p.seconds()),
        };
        let voci = self
            .playlist
            .iter()
            .map(|v| (v, self.segno.durate.nota(&v.uri)));
        if let Err(e) = sessione::salva(&sessione::percorso(), voci, self.corrente, secondi) {
            eprintln!("Impossibile salvare la sessione: {e}");
        }
    }

    /// Rimette playlist e brano com'erano, senza far partire niente.
    fn riprendi_sessione(&mut self) {
        if !self.impostazioni.riprendi || !self.playlist.is_empty() {
            return;
        }
        let Some(s) = sessione::carica(&sessione::percorso()) else {
            return;
        };
        self.estendi(s.voci);
        let Some(i) = s.corrente else { return };
        self.corrente = Some(i);
        self.riprendi = Some((i, s.secondi));
        self.segno.corrente.set(Some(i as u32));
        self.aggiorna_riga(i);
        self.titolo
            .set_label(&format!("{}. {}", i + 1, self.playlist[i].nome));
        self.tempo.set_label(&mm_ss(s.secondi));
        let vista = self.vista.clone();
        glib::idle_add_local_once(move || {
            vista.scroll_to(i as u32, None, gtk::ListScrollFlags::NONE, None);
        });
    }

    /// Sposta nel Cestino il file del brano in corso (si può recuperare dal Cestino),
    /// lo toglie dalla playlist e passa al brano successivo.
    /// Una radio non è un file: la togliamo solo dalla playlist.
    fn cestina_corrente(&mut self) {
        // Dopo una riapertura il brano è solo segnato, non sta suonando: non si tocca.
        if self.riprendi.is_some() {
            return;
        }
        let Some(i) = self.corrente else { return };
        let file = gio::File::for_uri(&self.playlist[i].uri);
        let nome = self.playlist[i].nome.clone();

        // Fermiamo la riproduzione prima, così il file non è più in uso.
        let _ = self.playbin.set_state(gst::State::Null);
        if file.path().is_some() {
            if let Err(errore) = file.trash(gio::Cancellable::NONE) {
                // Non spostato (per esempio un disco senza Cestino): riprende a suonare.
                let _ = self.playbin.set_state(gst::State::Playing);
                self.avviso(&format!("{} {errore}", t(Testo::ErroreCestino)));
                return;
            }
        }

        // Il brano arrivava da una playlist sul disco? Togliamo anche la sua riga,
        // se il file della playlist è scrivibile (altrimenti resta com'è).
        let mut da_dove = String::new();
        if let (true, Some(origine)) = (file.path().is_some(), &self.playlist[i].origine) {
            if togli_da_playlist(origine, &self.playlist[i].uri) {
                if let Some(nome_lista) = origine.file_name() {
                    da_dove = format!(" — {}", nome_lista.to_string_lossy());
                }
            }
        }

        self.rimuovi_voce(i);
        self.dopo_la_rimozione(i);
        self.avviso(&format!("{} {nome}{da_dove}", t(Testo::SpostatoNelCestino)));
    }

    /// Salva la playlist come M3U: percorsi completi per i file, indirizzi per le radio.
    fn salva_playlist(&mut self, file: &gio::File) {
        let mut testo = String::from("#EXTM3U\n");
        for voce in &self.playlist {
            let f = gio::File::for_uri(&voce.uri);
            let dove = f
                .path()
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| voce.uri.clone());
            let secondi = self.segno.durate.nota(&voce.uri).map_or(-1, |s| s as i64);
            testo.push_str(&format!("#EXTINF:{secondi},{}\n{dove}\n", voce.nome));
        }
        let esito = match file.path() {
            Some(p) => std::fs::write(&p, testo).map_err(|e| e.to_string()),
            None => Err("percorso non locale".into()),
        };
        match esito {
            Ok(()) => self.avviso(&format!(
                "{} {}",
                t(Testo::PlaylistSalvata),
                file.basename()
                    .map(|b| b.display().to_string())
                    .unwrap_or_default()
            )),
            Err(e) => self.avviso(&format!("{} {e}", t(Testo::ErroreSalvataggio))),
        }
    }

    /// Un messaggio nella riga piccola, che resta per qualche secondo
    /// prima che torni la riga con formato e qualità.
    fn avviso(&mut self, testo: &str) {
        self.dettagli.set_label(testo);
        self.avviso_fino = Some(std::time::Instant::now() + Duration::from_secs(4));
    }

    fn svuota(&mut self) {
        self.ferma();
        self.riprendi = None;
        self.giro.ricomincia();
        self.playlist.clear();
        self.elenco.remove_all();
        self.aggiorna_conteggio();
        self.corrente = None;
        self.segno.corrente.set(None);
        self.titolo.set_label(t(Testo::TrascinaQui));
        self.dettagli.set_label("");
    }

    /// Aggiunge voci in fondo alla playlist; se non stava suonando nulla, parte la prima nuova.
    fn aggiungi(&mut self, nuove: Vec<Voce>) {
        if nuove.is_empty() {
            return;
        }
        let prima_nuova = self.playlist.len();
        self.estendi(nuove);
        if self.corrente.is_none() {
            self.suona(prima_nuova);
        }
    }

    /// I "tag" arrivano dal file o dalla radio: titolo, codec, bitrate.
    /// Le radio mandano così il nome della stazione e il brano in onda.
    fn mostra_tag(&mut self, tag: &gst::TagList) {
        let Some(i) = self.corrente else { return };
        let testo = |t: &str| Some(t.trim().to_string()).filter(|t| !t.is_empty());
        let titolo = tag.get::<gst::tags::Title>().and_then(|t| testo(t.get()));

        if self.qualita.radio {
            if let Some(s) = tag
                .get::<gst::tags::Organization>()
                .and_then(|s| testo(s.get()))
            {
                self.qualita.stazione = Some(s);
            }
            if titolo.is_some() {
                self.qualita.in_onda = titolo;
            }
            // "Stazione — Brano", oppure quello che c'è dei due.
            let riga = match (&self.qualita.stazione, &self.qualita.in_onda) {
                (Some(s), Some(t)) => Some(format!("{s} — {t}")),
                (Some(x), None) | (None, Some(x)) => Some(x.clone()),
                (None, None) => None,
            };
            if let Some(riga) = riga {
                self.titolo.set_label(&format!("{}. {}", i + 1, riga));
            }
        } else if let Some(titolo) = titolo {
            self.titolo.set_label(&format!("{}. {}", i + 1, titolo));
        }
        if let Some(codec) = tag.get::<gst::tags::AudioCodec>() {
            self.qualita.codec = Some(codec.get().to_string());
        }
        let bitrate = tag
            .get::<gst::tags::Bitrate>()
            .or_else(|| tag.get::<gst::tags::NominalBitrate>());
        if let Some(b) = bitrate {
            if b.get() > 0 {
                self.qualita.bitrate = Some(b.get());
            }
        }
    }

    /// Compone la riga dei dettagli: formato, bit, frequenza, canali, bitrate.
    /// Frequenza, canali e bit li leggiamo dall'audio già decodificato.
    fn aggiorna_dettagli(&self, durata: Option<gst::ClockTime>) {
        if self.corrente.is_none()
            || self
                .avviso_fino
                .is_some_and(|fino| std::time::Instant::now() < fino)
        {
            return;
        }
        let q = &self.qualita;
        let mut parti = vec![q.formato()];

        let pad = self
            .playbin
            .emit_by_name::<Option<gst::Pad>>("get-audio-pad", &[&0i32]);
        if let Some(caps) = pad.and_then(|p| p.current_caps()) {
            if let Some(s) = caps.structure(0) {
                if q.senza_perdita() {
                    if let Some(b) = s.get::<&str>("format").ok().and_then(bit) {
                        parti.push(format!("{b} bit"));
                    }
                }
                if let Ok(rate) = s.get::<i32>("rate") {
                    parti.push(khz(rate));
                }
                if let Ok(n) = s.get::<i32>("channels") {
                    parti.push(canali(n));
                }
            }
        }

        // Bitrate: dai tag se c'è, altrimenti stimato da dimensione e durata del file.
        let kbps = q.bitrate.map(|b| b / 1000).or_else(|| {
            let (dim, dur) = (q.dimensione?, durata?.seconds());
            (dur > 0).then(|| (dim * 8 / dur / 1000) as u32)
        });
        if let Some(k) = kbps {
            parti.push(format!("{k} kbps"));
        }

        let riga = parti.join(" · ");
        if self.dettagli.label() != riga {
            #[cfg(debug_assertions)]
            eprintln!("dettagli: {riga}");
            self.dettagli.set_label(&riga);
        }
    }

    /// Chiamata dal timer: aggiorna tempo e barra di avanzamento.
    fn aggiorna_tempo(&self) {
        let Some(posizione) = self.playbin.query_position::<gst::ClockTime>() else {
            return;
        };
        let durata = self.playbin.query_duration::<gst::ClockTime>();
        self.aggiorna_dettagli(durata);
        // Le radio a volte dichiarano una durata finta: per loro vale sempre "LIVE".
        match durata.filter(|_| !self.qualita.radio) {
            Some(durata) => {
                if let Some(voce) = self.corrente.and_then(|i| self.playlist.get(i)) {
                    if durata.seconds() > 0 {
                        self.segno.durate.imposta(&voce.uri, durata.seconds());
                        self.segno.mostra_durate();
                    }
                }
                self.barra.set_sensitive(true);
                self.barra.set_range(0.0, durata.seconds() as f64);
                self.barra.set_value(posizione.mseconds() as f64 / 1000.0);
                self.tempo.set_label(&format!(
                    "{} / {}",
                    mm_ss(posizione.seconds()),
                    mm_ss(durata.seconds())
                ));
            }
            // Uno stream radio non ha durata: niente barra, solo il tempo d'ascolto.
            None => {
                self.barra.set_sensitive(false);
                self.barra.set_value(0.0);
                self.tempo
                    .set_label(&format!("{}  ● LIVE", mm_ss(posizione.seconds())));
            }
        }
    }
}

fn mm_ss(secondi: u64) -> String {
    format!("{:02}:{:02}", secondi / 60, secondi % 60)
}

fn estensione(nome: &str) -> String {
    Path::new(nome.split(['?', '#']).next().unwrap_or(nome))
        .extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

/// Nome leggibile di una voce: per i file il nome senza estensione, per gli stream l'indirizzo.
/// Esercizio: leggere i tag dei file (crate `lofty`).
fn nome_da_file(file: &gio::File) -> String {
    match file.path() {
        Some(p) => p
            .file_stem()
            .map(|s| s.to_string_lossy().replace('_', " "))
            .unwrap_or_default(),
        None => file.uri().to_string(),
    }
}

/// Una voce scritta in una playlist ("album/01.mp3", "/musica/x.flac", "http://…")
/// diventa un file: i percorsi relativi partono dalla cartella della playlist.
fn risolvi_voce(base: Option<&gio::File>, voce: &str) -> gio::File {
    if voce.contains("://") {
        gio::File::for_uri(voce)
    } else if Path::new(voce).is_absolute() {
        gio::File::for_path(voce)
    } else {
        match base {
            Some(b) => b.resolve_relative_path(voce.replace('\\', "/")),
            None => gio::File::for_path(voce),
        }
    }
}

/// Legge una playlist (locale o online) e restituisce le sue voci.
/// I percorsi relativi vengono risolti rispetto alla cartella della playlist.
fn leggi_playlist(file: &gio::File) -> Vec<Voce> {
    let Ok((byte, _)) = file.load_contents(gio::Cancellable::NONE) else {
        eprintln!("Impossibile leggere la playlist {}", file.uri());
        return Vec::new();
    };
    let testo = String::from_utf8_lossy(&byte);
    let base = file.parent();
    let origine = file.path();
    let voce = |f: gio::File, nome: String, durata: Option<u64>| Voce {
        id: 0,
        uri: f.uri().to_string(),
        nome,
        durata,
        origine: origine.clone(),
    };
    // Nelle playlist -1 (o 0) vuol dire "durata sconosciuta".
    let secondi = |t: &str| t.trim().parse::<u64>().ok().filter(|s| *s > 0);

    let mut voci = Vec::new();
    if estensione(&file.uri()) == "pls" {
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
            let f = risolvi_voce(base.as_ref(), &indirizzo);
            let nome = titoli.remove(&n).unwrap_or_else(|| nome_da_file(&f));
            let durata = lunghezze.get(&n).and_then(|t| secondi(t));
            voci.push(voce(f, nome, durata));
        }
    } else {
        // Formato M3U: una voce per riga; "#EXTINF:durata,Titolo" dà il nome alla riga dopo.
        let mut prossimo_nome: Option<String> = None;
        let mut prossima_durata: Option<u64> = None;
        for riga in testo.lines().map(str::trim) {
            if let Some(info) = riga.strip_prefix("#EXTINF:") {
                prossimo_nome = info.split_once(',').map(|(_, t)| t.trim().to_string());
                // "123" oppure "123 chiave=valore…" prima della virgola.
                prossima_durata = info.split([',', ' ']).next().and_then(|t| secondi(t));
            } else if !riga.is_empty() && !riga.starts_with('#') {
                let f = risolvi_voce(base.as_ref(), riga);
                let nome = prossimo_nome.take().unwrap_or_else(|| nome_da_file(&f));
                voci.push(voce(f, nome, prossima_durata.take()));
            }
        }
    }
    voci
}

/// Toglie da una playlist locale tutte le voci che puntano a `uri`.
/// Tocca il file solo se lo possiamo scrivere; altrimenti lo lascia com'è.
/// Restituisce `true` se il file è stato riscritto.
fn togli_da_playlist(playlist: &Path, uri: &str) -> bool {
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
    let base = gio::File::for_path(playlist).parent();
    let punta_al_brano = |voce: &str| risolvi_voce(base.as_ref(), voce.trim()).uri() == uri;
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
fn raccogli(file: &gio::File, risultato: &mut Vec<Voce>) {
    let uri = file.uri();
    let est = estensione(&uri);
    if ESTENSIONI_PLAYLIST.contains(&est.as_str()) {
        risultato.extend(leggi_playlist(file));
        return;
    }
    match file.path() {
        Some(percorso) if percorso.is_dir() => {
            let Ok(voci) = std::fs::read_dir(&percorso) else {
                return;
            };
            let mut figli: Vec<_> = voci.filter_map(|v| v.ok().map(|v| v.path())).collect();
            figli.sort();
            for figlio in figli {
                raccogli(&gio::File::for_path(figlio), risultato);
            }
        }
        Some(_) if !ESTENSIONI_AUDIO.contains(&est.as_str()) => {}
        // File audio locale, oppure indirizzo di uno stream.
        _ => risultato.push(Voce {
            id: 0,
            uri: uri.to_string(),
            nome: nome_da_file(file),
            durata: None,
            origine: None,
        }),
    }
}

fn pulsante(icona: &str, descrizione: &str) -> gtk::Button {
    let b = gtk::Button::from_icon_name(icona);
    b.set_tooltip_text(Some(descrizione));
    b.add_css_class("flat");
    b
}

/// Il pulsante "radio": apre un riquadro dove incollare l'indirizzo di uno stream
/// (o di una playlist online .m3u/.pls).
fn pulsante_radio(stato: &Rc<RefCell<Stato>>) -> gtk::MenuButton {
    let campo = gtk::Entry::new();
    campo.set_placeholder_text(Some(t(Testo::IndirizzoRadio)));
    campo.set_width_chars(32);

    let aggiungi = gtk::Button::with_label(t(Testo::Ascolta));
    aggiungi.add_css_class("suggested-action");

    let riga = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    riga.append(&campo);
    riga.append(&aggiungi);

    let riquadro = gtk::Popover::new();
    riquadro.set_child(Some(&riga));

    let menu = gtk::MenuButton::new();
    menu.set_icon_name("rustabile-radio-symbolic");
    menu.set_tooltip_text(Some(t(Testo::AggiungiRadio)));
    menu.add_css_class("flat");
    menu.set_popover(Some(&riquadro));

    let conferma = {
        let stato = stato.clone();
        let campo = campo.clone();
        let riquadro = riquadro.clone();
        move || {
            let testo = campo.text().trim().to_string();
            if testo.is_empty() {
                return;
            }
            let mut nuove = Vec::new();
            raccogli(&gio::File::for_uri(&testo), &mut nuove);
            // Una radio aggiunta a mano parte subito.
            stato.borrow_mut().aggiungi_e_suona(nuove);
            campo.set_text("");
            riquadro.popdown();
        }
    };
    let c = conferma.clone();
    aggiungi.connect_clicked(move |_| c());
    campo.connect_activate(move |_| conferma());
    menu
}

/// Quello che mostra una riga della griglia (il numero è la sua posizione).
struct Riga {
    uri: String,
    nome: String,
}

type Etichette = RefCell<std::collections::HashMap<u32, glib::WeakRef<gtk::Label>>>;

/// Chi suona adesso nel pannello, le durate conosciute e le etichette a vista.
/// La griglia ricicla poche righe mentre scorri: teniamo traccia di quale
/// etichetta mostra quale posizione, per aggiornarla senza toccare l'elenco.
#[derive(Default)]
struct Segno {
    corrente: std::cell::Cell<Option<u32>>,
    numeri: Etichette,
    celle_durata: Etichette,
    /// L'indirizzo mostrato da ogni cella di durata a vista.
    uri_a_vista: RefCell<std::collections::HashMap<u32, String>>,
    durate: durate::Durate,
}

impl Segno {
    /// Riscrive le durate delle righe a vista con quello che sappiamo adesso.
    fn mostra_durate(&self) {
        let uri = self.uri_a_vista.borrow();
        for (posizione, etichetta) in self.celle_durata.borrow().iter() {
            if let (Some(etichetta), Some(uri)) = (etichetta.upgrade(), uri.get(posizione)) {
                let testo = testo_durata(self.durate.nota(uri));
                if etichetta.label() != testo {
                    etichetta.set_label(&testo);
                }
            }
        }
    }
}

fn numero_o_segno(posizione: u32, corrente: bool) -> String {
    if corrente {
        "▶".into()
    } else {
        (posizione + 1).to_string()
    }
}

fn testo_durata(secondi: Option<u64>) -> String {
    match secondi {
        Some(s) if s >= 3600 => format!("{}:{:02}:{:02}", s / 3600, s / 60 % 60, s % 60),
        Some(s) => format!("{}:{:02}", s / 60, s % 60),
        None => String::new(),
    }
}

/// Tasto destro per togliere il brano, trascinamento per spostarlo. Le celle
/// chiedono le cose alla finestra con le sue azioni "togli" e "sposta".
fn gesti_della_riga(cella: &gtk::ColumnViewCell, etichetta: &gtk::Label) {
    let destro = gtk::GestureClick::new();
    destro.set_button(gdk::BUTTON_SECONDARY);
    let c = cella.downgrade();
    let e = etichetta.downgrade();
    destro.connect_pressed(move |gesto, _, x, y| {
        let (Some(cella), Some(etichetta)) = (c.upgrade(), e.upgrade()) else {
            return;
        };
        gesto.set_state(gtk::EventSequenceState::Claimed);
        let voce = gio::MenuItem::new(Some(t(Testo::Togli)), None);
        voce.set_action_and_target_value(Some("win.togli"), Some(&cella.position().to_variant()));
        let modello = gio::Menu::new();
        modello.append_item(&voce);
        let menu = gtk::PopoverMenu::from_model(Some(&modello));
        menu.set_parent(&etichetta);
        menu.set_pointing_to(Some(&gdk::Rectangle::new(x as i32, y as i32, 1, 1)));
        menu.set_has_arrow(false);
        // Si stacca dopo, quando l'azione scelta è già partita.
        menu.connect_closed(|m| {
            let m = m.clone();
            glib::idle_add_local_once(move || m.unparent());
        });
        menu.popup();
    });
    etichetta.add_controller(destro);

    let presa = gtk::DragSource::new();
    presa.set_actions(gdk::DragAction::MOVE);
    let c = cella.downgrade();
    presa.connect_prepare(move |_, _, _| {
        let posizione = c.upgrade()?.position();
        Some(gdk::ContentProvider::for_value(&posizione.to_value()))
    });
    etichetta.add_controller(presa);

    let arrivo = gtk::DropTarget::new(u32::static_type(), gdk::DragAction::MOVE);
    let c = cella.downgrade();
    let e = etichetta.downgrade();
    arrivo.connect_drop(move |_, valore, _, _| {
        let (Some(cella), Some(etichetta), Ok(da)) =
            (c.upgrade(), e.upgrade(), valore.get::<u32>())
        else {
            return false;
        };
        etichetta
            .activate_action("win.sposta", Some(&(da, cella.position()).to_variant()))
            .is_ok()
    });
    etichetta.add_controller(arrivo);
}

/// Una colonna di testo: `riempi` scrive l'etichetta quando la riga va a vista.
fn colonna(
    titolo: Option<&str>,
    allineamento: f32,
    riempi: impl Fn(u32, &Riga, &gtk::Label) + 'static,
    libera: impl Fn(&gtk::Label) + 'static,
) -> gtk::ColumnViewColumn {
    let fabbrica = gtk::SignalListItemFactory::new();
    fabbrica.connect_setup(move |_, oggetto| {
        let cella = oggetto
            .downcast_ref::<gtk::ColumnViewCell>()
            .expect("cella");
        let etichetta = gtk::Label::new(None);
        etichetta.set_xalign(allineamento);
        etichetta.set_ellipsize(gtk::pango::EllipsizeMode::End);
        cella.set_child(Some(&etichetta));
        gesti_della_riga(cella, &etichetta);
    });
    fabbrica.connect_bind(move |_, oggetto| {
        let cella = oggetto
            .downcast_ref::<gtk::ColumnViewCell>()
            .expect("cella");
        let (Some(dati), Some(etichetta)) = (
            cella.item().and_downcast::<glib::BoxedAnyObject>(),
            cella.child().and_downcast::<gtk::Label>(),
        ) else {
            return;
        };
        riempi(cella.position(), &dati.borrow::<Riga>(), &etichetta);
    });
    fabbrica.connect_unbind(move |_, oggetto| {
        let cella = oggetto
            .downcast_ref::<gtk::ColumnViewCell>()
            .expect("cella");
        if let Some(etichetta) = cella.child().and_downcast::<gtk::Label>() {
            libera(&etichetta);
        }
    });
    gtk::ColumnViewColumn::new(titolo, Some(fabbrica))
}

fn dimentica(etichette: &Etichette, etichetta: &gtk::Label) {
    etichette
        .borrow_mut()
        .retain(|_, w| w.upgrade().as_ref() != Some(etichetta));
}

/// La griglia della playlist: numero, titolo e durata.
/// Crea solo le righe visibili, quindi regge anche playlist di migliaia di radio;
/// e solo per quelle va a leggere la durata dal file.
fn crea_vista_playlist(elenco: &gio::ListStore, segno: &Rc<Segno>) -> gtk::ColumnView {
    let vista = gtk::ColumnView::new(Some(gtk::NoSelection::new(Some(elenco.clone()))));
    vista.set_single_click_activate(true);
    vista.set_show_row_separators(true);
    vista.set_show_column_separators(true);
    vista.add_css_class("playlist");
    vista.add_css_class("data-table");

    let (s, s2) = (segno.clone(), segno.clone());
    let numero = colonna(
        Some("#"),
        1.0,
        move |posizione, _, etichetta| {
            etichetta.set_label(&numero_o_segno(
                posizione,
                s.corrente.get() == Some(posizione),
            ));
            s.numeri
                .borrow_mut()
                .insert(posizione, etichetta.downgrade());
        },
        move |etichetta| dimentica(&s2.numeri, etichetta),
    );
    numero.set_fixed_width(52);

    let titolo = colonna(
        Some(t(Testo::ColonnaTitolo)),
        0.0,
        |_, riga, etichetta| {
            etichetta.set_label(&riga.nome);
        },
        |_| {},
    );
    titolo.set_expand(true);

    let (s, s2) = (segno.clone(), segno.clone());
    let durata = colonna(
        Some(t(Testo::ColonnaDurata)),
        1.0,
        move |posizione, riga, etichetta| {
            s.durate.richiedi(&riga.uri);
            etichetta.set_label(&testo_durata(s.durate.nota(&riga.uri)));
            s.uri_a_vista
                .borrow_mut()
                .insert(posizione, riga.uri.clone());
            s.celle_durata
                .borrow_mut()
                .insert(posizione, etichetta.downgrade());
        },
        move |etichetta| dimentica(&s2.celle_durata, etichetta),
    );
    durata.set_fixed_width(68);

    for c in [&numero, &titolo, &durata] {
        vista.append_column(c);
    }
    vista
}

/// Il pannello playlist sotto i comandi, come nei lettori di una volta:
/// l'elenco dei brani (un clic per farne partire uno), il conteggio e "Svuota".
fn pannello_playlist(stato: &Rc<RefCell<Stato>>) -> gtk::Box {
    let (vista, conteggio) = {
        let s = stato.borrow();
        (s.vista.clone(), s.conteggio.clone())
    };

    let st = stato.clone();
    vista.connect_activate(move |_, posizione| st.borrow_mut().suona(posizione as usize));

    let scorrimento = gtk::ScrolledWindow::new();
    scorrimento.set_child(Some(&vista));
    scorrimento.set_hscrollbar_policy(gtk::PolicyType::Never);
    // La barra ha il suo posto: se passasse sopra l'elenco coprirebbe le durate.
    scorrimento.set_overlay_scrolling(false);
    scorrimento.set_min_content_height(220);
    scorrimento.set_vexpand(true);
    scorrimento.set_has_frame(true);

    let svuota = gtk::Button::with_label(t(Testo::Svuota));
    svuota.add_css_class("flat");
    let st = stato.clone();
    svuota.connect_clicked(move |_| st.borrow_mut().svuota());

    conteggio.set_hexpand(true);
    conteggio.set_xalign(0.0);
    conteggio.add_css_class("dim-label");
    conteggio.add_css_class("caption");

    let piede = gtk::Box::new(gtk::Orientation::Horizontal, 6);
    piede.append(&conteggio);
    piede.append(&svuota);

    let pannello = gtk::Box::new(gtk::Orientation::Vertical, 4);
    pannello.set_margin_top(6);
    pannello.append(&scorrimento);
    pannello.append(&piede);
    pannello
}

/// Finestrella delle preferenze: due interruttori, salvati subito su file.
fn mostra_preferenze(finestra: &gtk::ApplicationWindow, stato: &Rc<RefCell<Stato>>) {
    let riga = |titolo: &str, spiegazione: &str, attivo: bool| {
        let testi = gtk::Box::new(gtk::Orientation::Vertical, 2);
        testi.set_hexpand(true);
        let t = gtk::Label::new(Some(titolo));
        t.set_xalign(0.0);
        let s = gtk::Label::new(Some(spiegazione));
        s.set_xalign(0.0);
        s.set_wrap(true);
        s.set_max_width_chars(40);
        s.add_css_class("dim-label");
        s.add_css_class("caption");
        testi.append(&t);
        testi.append(&s);
        let interruttore = gtk::Switch::new();
        interruttore.set_active(attivo);
        interruttore.set_valign(gtk::Align::Center);
        let r = gtk::Box::new(gtk::Orientation::Horizontal, 12);
        r.append(&testi);
        r.append(&interruttore);
        (r, interruttore)
    };

    let imp = &stato.borrow().impostazioni;
    let (r2, trascina) = riga(
        t(Testo::TrascinaSuona),
        t(Testo::TrascinaSuonaSpiegazione),
        imp.trascina_suona,
    );

    let colonna = gtk::Box::new(gtk::Orientation::Vertical, 18);
    colonna.set_margin_top(18);
    colonna.set_margin_bottom(18);
    colonna.set_margin_start(18);
    colonna.set_margin_end(18);
    colonna.append(&r2);
    let (r3, riprendi) = riga(
        t(Testo::Riprendi),
        t(Testo::RiprendiSpiegazione),
        imp.riprendi,
    );
    colonna.append(&r3);
    let s = stato.clone();
    riprendi.connect_active_notify(move |i| {
        let mut stato = s.borrow_mut();
        stato.impostazioni.riprendi = i.is_active();
        stato.impostazioni.salva();
    });
    colonna.append(&riga_lingua(stato));

    let s = stato.clone();
    trascina.connect_active_notify(move |i| {
        let mut stato = s.borrow_mut();
        stato.impostazioni.trascina_suona = i.is_active();
        stato.impostazioni.salva();
    });

    gtk::Window::builder()
        .title(t(Testo::Preferenze))
        .transient_for(finestra)
        .modal(true)
        .resizable(false)
        .child(&colonna)
        .build()
        .present();
}

/// Scelta della lingua: "Automatica" segue il desktop. Vale dalla prossima apertura.
fn riga_lingua(stato: &Rc<RefCell<Stato>>) -> gtk::Box {
    const CODICI: [&str; 7] = ["auto", "it", "en", "de", "es", "fr", "pt"];
    let nomi = [
        t(Testo::LinguaAutomatica),
        "Italiano",
        "English",
        "Deutsch",
        "Español",
        "Français",
        "Português",
    ];
    let scelta = gtk::DropDown::from_strings(&nomi);
    let attuale = stato.borrow().impostazioni.lingua.clone();
    let indice = CODICI.iter().position(|c| *c == attuale).unwrap_or(0);
    scelta.set_selected(indice as u32);
    scelta.set_valign(gtk::Align::Center);

    let s = stato.clone();
    scelta.connect_selected_notify(move |d| {
        let mut stato = s.borrow_mut();
        stato.impostazioni.lingua = CODICI[d.selected() as usize].to_string();
        stato.impostazioni.salva();
    });

    let testi = gtk::Box::new(gtk::Orientation::Vertical, 2);
    testi.set_hexpand(true);
    let titolo = gtk::Label::new(Some(t(Testo::TitoloLingua)));
    titolo.set_xalign(0.0);
    let nota = gtk::Label::new(Some(t(Testo::LinguaSpiegazione)));
    nota.set_xalign(0.0);
    nota.add_css_class("dim-label");
    nota.add_css_class("caption");
    testi.append(&titolo);
    testi.append(&nota);

    let riga = gtk::Box::new(gtk::Orientation::Horizontal, 12);
    riga.append(&testi);
    riga.append(&scelta);
    riga
}

fn mostra_informazioni(finestra: &gtk::ApplicationWindow) {
    gtk::AboutDialog::builder()
        .transient_for(finestra)
        .modal(true)
        .program_name("Rustabile")
        .version(env!("CARGO_PKG_VERSION"))
        .comments(t(Testo::Descrizione))
        .logo_icon_name(APP_ID)
        .authors(["andreae75"])
        .license_type(gtk::License::MitX11)
        .website(env!("CARGO_PKG_REPOSITORY"))
        .build()
        .present();
}

/// Vero se in questa finestra si sta scrivendo in un campo di testo:
/// allora i tasti (Spazio, Canc, lettere) servono al testo, non al lettore.
fn sta_scrivendo(finestra: &gtk::ApplicationWindow) -> bool {
    gtk::prelude::GtkWindowExt::focus(finestra)
        .is_some_and(|f| f.type_().is_a(gtk::Editable::static_type()))
}

/// Le azioni del lettore (play/pausa, stop, avanti, indietro, volume),
/// a cui `main` collega le scorciatoie da tastiera.
fn azioni_lettore(finestra: &gtk::ApplicationWindow, stato: &Rc<RefCell<Stato>>) {
    let azioni: [(&str, fn(&mut Stato)); 6] = [
        ("play_pausa", Stato::play_pausa),
        ("ferma", Stato::ferma),
        ("avanti", Stato::avanti),
        ("indietro", Stato::indietro),
        ("volume_su", |s| s.cambia_volume(0.05)),
        ("volume_giu", |s| s.cambia_volume(-0.05)),
    ];
    for (nome, fai) in azioni {
        let azione = gio::SimpleAction::new(nome, None);
        let (w, s) = (finestra.clone(), stato.clone());
        azione.connect_activate(move |_, _| {
            if !sta_scrivendo(&w) {
                fai(&mut s.borrow_mut());
            }
        });
        finestra.add_action(&azione);
    }
}

/// Casuale, ripeti, e le richieste delle righe della griglia (togli, sposta).
fn azioni_playlist(finestra: &gtk::ApplicationWindow, stato: &Rc<RefCell<Stato>>) {
    let (casuale, ripeti) = {
        let s = stato.borrow();
        (s.impostazioni.casuale, s.impostazioni.ripeti)
    };
    for (nome, acceso) in [("casuale", casuale), ("ripeti", ripeti)] {
        let azione = gio::SimpleAction::new_stateful(nome, None, &acceso.to_variant());
        let (w, s) = (finestra.clone(), stato.clone());
        azione.connect_activate(move |azione, _| {
            if sta_scrivendo(&w) {
                return;
            }
            let acceso = !azione
                .state()
                .and_then(|v| v.get::<bool>())
                .unwrap_or(false);
            azione.set_state(&acceso.to_variant());
            let mut stato = s.borrow_mut();
            if nome == "casuale" {
                stato.impostazioni.casuale = acceso;
                // Il giro casuale comincia dal brano in corso.
                stato.giro.ricomincia();
                if let Some(id) = stato.corrente.map(|i| stato.playlist[i].id) {
                    stato.giro.segna(id);
                }
            } else {
                stato.impostazioni.ripeti = acceso;
            }
            stato.impostazioni.salva();
        });
        finestra.add_action(&azione);
    }

    let togli = gio::SimpleAction::new("togli", Some(glib::VariantTy::UINT32));
    let s = stato.clone();
    togli.connect_activate(move |_, v| {
        if let Some(i) = v.and_then(|v| v.get::<u32>()) {
            s.borrow_mut().togli(i as usize);
        }
    });
    finestra.add_action(&togli);

    let tipo = <(u32, u32)>::static_variant_type();
    let sposta = gio::SimpleAction::new("sposta", Some(&tipo));
    let s = stato.clone();
    sposta.connect_activate(move |_, v| {
        if let Some((da, a)) = v.and_then(|v| v.get::<(u32, u32)>()) {
            s.borrow_mut().sposta(da as usize, a as usize);
        }
    });
    finestra.add_action(&sposta);
}

/// Il pulsante con il menu: Preferenze e Informazioni.
fn pulsante_menu(finestra: &gtk::ApplicationWindow, stato: &Rc<RefCell<Stato>>) -> gtk::MenuButton {
    let preferenze = gio::SimpleAction::new("preferenze", None);
    let (w, s) = (finestra.clone(), stato.clone());
    preferenze.connect_activate(move |_, _| mostra_preferenze(&w, &s));
    finestra.add_action(&preferenze);

    let informazioni = gio::SimpleAction::new("informazioni", None);
    let w = finestra.clone();
    informazioni.connect_activate(move |_, _| mostra_informazioni(&w));
    finestra.add_action(&informazioni);

    // Sposta nel Cestino il brano in corso: anche col tasto Canc (vedi `main`).
    let cestina = gio::SimpleAction::new("cestina", None);
    let (w, s) = (finestra.clone(), stato.clone());
    cestina.connect_activate(move |_, _| {
        // Se stai scrivendo (per esempio l'indirizzo di una radio), Canc cancella
        // il testo e basta: non deve mai finire un brano nel Cestino per sbaglio.
        if !sta_scrivendo(&w) {
            s.borrow_mut().cestina_corrente();
        }
    });
    finestra.add_action(&cestina);

    // Salta al brano, come il tasto J di Winamp.
    let salta = gio::SimpleAction::new("salta", None);
    let (w, s) = (finestra.clone(), stato.clone());
    salta.connect_activate(move |_, _| {
        if !sta_scrivendo(&w) {
            salta::mostra(&w, &s);
        }
    });
    finestra.add_action(&salta);

    // Apri cartella… e Salva playlist…: finestre di scelta file di GNOME.
    let apri = gio::SimpleAction::new("apri_cartella", None);
    let (w, s) = (finestra.clone(), stato.clone());
    apri.connect_activate(move |_, _| {
        let s = s.clone();
        gtk::FileDialog::builder()
            .title(t(Testo::ApriCartella))
            .build()
            .select_folder(Some(&w), gio::Cancellable::NONE, move |scelta| {
                if let Ok(cartella) = scelta {
                    let mut nuove = Vec::new();
                    raccogli(&cartella, &mut nuove);
                    s.borrow_mut().aggiungi_e_suona(nuove);
                }
            });
    });
    finestra.add_action(&apri);

    let salva = gio::SimpleAction::new("salva_playlist", None);
    let (w, s) = (finestra.clone(), stato.clone());
    salva.connect_activate(move |_, _| {
        let s = s.clone();
        gtk::FileDialog::builder()
            .title(t(Testo::SalvaPlaylist))
            .initial_name("playlist.m3u")
            .build()
            .save(Some(&w), gio::Cancellable::NONE, move |scelta| {
                if let Ok(file) = scelta {
                    s.borrow_mut().salva_playlist(&file);
                }
            });
    });
    finestra.add_action(&salva);

    let modello = gio::Menu::new();
    let file = gio::Menu::new();
    file.append(Some(t(Testo::ApriCartella)), Some("win.apri_cartella"));
    file.append(Some(t(Testo::SalvaPlaylist)), Some("win.salva_playlist"));
    modello.append_section(None, &file);
    let brano = gio::Menu::new();
    brano.append(Some(t(Testo::SaltaAlBrano)), Some("win.salta"));
    brano.append(Some(t(Testo::InfoBrano)), Some("win.info"));
    brano.append(Some(t(Testo::Cestina)), Some("win.cestina"));
    modello.append_section(None, &brano);
    let generale = gio::Menu::new();
    generale.append(Some(t(Testo::Preferenze)), Some("win.preferenze"));
    generale.append(Some(t(Testo::Informazioni)), Some("win.informazioni"));
    modello.append_section(None, &generale);

    let menu = gtk::MenuButton::new();
    menu.set_icon_name("open-menu-symbolic");
    menu.set_tooltip_text(Some(t(Testo::Menu)));
    menu.add_css_class("flat");
    menu.set_menu_model(Some(&modello));
    menu
}

/// Testo trascinato (per esempio un link da un browser): una voce per riga.
fn file_da_testo(testo: &str) -> Vec<gio::File> {
    testo
        .lines()
        .map(str::trim)
        .filter(|r| !r.is_empty() && !r.starts_with('#'))
        .map(|r| {
            if r.contains("://") {
                gio::File::for_uri(r)
            } else {
                gio::File::for_path(r)
            }
        })
        .collect()
}

/// La finestra e il suo stato, creati una volta sola e riusati da "activate" e "open".
type Finestra = (gtk::ApplicationWindow, Rc<RefCell<Stato>>);

fn costruisci_finestra(app: &gtk::Application) -> Finestra {
    // --- Widget -----------------------------------------------------------
    let titolo = gtk::Label::new(Some(t(Testo::TrascinaQui)));
    titolo.set_ellipsize(gtk::pango::EllipsizeMode::End);
    titolo.set_xalign(0.0);

    let tempo = gtk::Label::new(Some("00:00"));
    tempo.add_css_class("tempo");
    tempo.set_xalign(0.0);

    let dettagli = gtk::Label::new(None);
    dettagli.add_css_class("dettagli");
    dettagli.set_ellipsize(gtk::pango::EllipsizeMode::End);
    dettagli.set_xalign(0.0);

    let display = gtk::Box::new(gtk::Orientation::Vertical, 2);
    display.add_css_class("display");
    // Accanto al tempo, in piccolo, le informazioni sul brano (Ctrl+I).
    let informa = gtk::Button::from_icon_name("help-about-symbolic");
    informa.set_tooltip_text(Some(&format!("{} (Ctrl+I)", t(Testo::InfoBrano))));
    informa.set_action_name(Some("win.info"));
    informa.add_css_class("flat");
    informa.add_css_class("info-brano");
    informa.set_halign(gtk::Align::End);
    informa.set_valign(gtk::Align::Start);
    tempo.set_hexpand(true);
    let in_cima = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    in_cima.append(&tempo);
    in_cima.append(&informa);
    display.append(&in_cima);
    display.append(&titolo);
    display.append(&dettagli);
    let vu = vumeter::VuMeter::new();
    display.append(vu.widget());

    let barra = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 1.0);
    barra.set_draw_value(false);

    let indietro = pulsante(
        "media-skip-backward-symbolic",
        &format!("{} (Ctrl+←)", t(Testo::Indietro)),
    );
    let pulsante_play = pulsante(
        "media-playback-start-symbolic",
        &format!("{} ({})", t(Testo::PlayPausa), t(Testo::TastoSpazio)),
    );
    let ferma = pulsante(
        "media-playback-stop-symbolic",
        &format!("{} (Ctrl+.)", t(Testo::Stop)),
    );
    let avanti = pulsante(
        "media-skip-forward-symbolic",
        &format!("{} (Ctrl+→)", t(Testo::Avanti)),
    );

    let volume = gtk::Scale::with_range(gtk::Orientation::Horizontal, 0.0, 1.0, 0.05);
    volume.set_draw_value(false);
    let impostazioni = Impostazioni::carica();
    volume.set_value(impostazioni.volume);
    volume.set_hexpand(true);
    volume.set_tooltip_text(Some(t(Testo::Volume)));

    // --- Motore audio ---------------------------------------------------------
    let playbin = gst::ElementFactory::make("playbin")
        .build()
        .expect("GStreamer: manca l'elemento playbin");
    playbin.set_property("volume", volume.value());
    // Il misuratore di livello sta in mezzo al flusso audio, senza toccarlo.
    // Se manca (pacchetto gstreamer1.0-plugins-good) si suona lo stesso, senza VU meter.
    match vumeter::misuratore() {
        Some(livello) => playbin.set_property("audio-filter", &livello),
        None => vu.widget().set_visible(false),
    }

    let elenco = gio::ListStore::new::<glib::BoxedAnyObject>();
    let segno = Rc::new(Segno::default());
    let stato = Rc::new(RefCell::new(Stato {
        playbin: playbin.clone(),
        playlist: Vec::new(),
        corrente: None,
        titolo,
        tempo,
        barra: barra.clone(),
        pulsante_play: pulsante_play.clone(),
        volume: volume.clone(),
        dettagli,
        vu: vu.clone(),
        giro: ordine::Giro::default(),
        prossimo_id: 0,
        errori: 0,
        riprendi: None,
        salta_a: None,
        qualita: Qualita::default(),
        impostazioni,
        elenco: elenco.clone(),
        vista: crea_vista_playlist(&elenco, &segno),
        segno: segno.clone(),
        avviso_fino: None,
        conteggio: gtk::Label::new(None),
        _guardia_bus: None,
    }));
    stato.borrow().aggiorna_conteggio();

    // Pannello playlist sotto i comandi, che si apre e chiude con un pulsante.
    let mostra_playlist = gtk::ToggleButton::new();
    mostra_playlist.set_icon_name("view-list-symbolic");
    mostra_playlist.set_tooltip_text(Some(t(Testo::MostraPlaylist)));
    mostra_playlist.add_css_class("flat");
    let tendina = gtk::Revealer::new();
    tendina.set_transition_type(gtk::RevealerTransitionType::SlideDown);
    tendina.set_child(Some(&pannello_playlist(&stato)));

    let comandi = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    for b in [&indietro, &pulsante_play, &ferma, &avanti] {
        comandi.append(b);
    }
    comandi.append(&mostra_playlist);
    comandi.append(&pulsante_radio(&stato));
    comandi.append(&gtk::Image::from_icon_name("audio-volume-medium-symbolic"));
    comandi.append(&volume);

    let contenuto = gtk::Box::new(gtk::Orientation::Vertical, 6);
    contenuto.set_margin_top(8);
    contenuto.set_margin_bottom(8);
    contenuto.set_margin_start(8);
    contenuto.set_margin_end(8);
    contenuto.append(&display);
    barra.set_hexpand(true);
    let riga_barra = gtk::Box::new(gtk::Orientation::Horizontal, 2);
    riga_barra.append(&barra);
    for (azione, icona, nome) in [
        (
            "win.casuale",
            "media-playlist-shuffle-symbolic",
            format!("{} (S)", t(Testo::Casuale)),
        ),
        (
            "win.ripeti",
            "media-playlist-repeat-symbolic",
            format!("{} (R)", t(Testo::Ripeti)),
        ),
    ] {
        let b = gtk::ToggleButton::new();
        b.set_icon_name(icona);
        b.set_tooltip_text(Some(&nome));
        b.add_css_class("flat");
        b.set_action_name(Some(azione));
        riga_barra.append(&b);
    }
    contenuto.append(&riga_barra);
    contenuto.append(&comandi);
    contenuto.append(&tendina);

    let informazioni_brano = gio::SimpleAction::new("info", None);
    let finestra = gtk::ApplicationWindow::builder()
        .application(app)
        .title("Rustabile")
        .default_width(380)
        .child(&contenuto)
        .build();
    comandi.append(&pulsante_menu(&finestra, &stato));
    azioni_lettore(&finestra, &stato);
    azioni_playlist(&finestra, &stato);
    let (w, s) = (finestra.clone(), stato.clone());
    informazioni_brano.connect_activate(move |_, _| info::mostra(&w, &s.borrow()));
    finestra.add_action(&informazioni_brano);

    // Niente "Ingrandisci": un mini lettore a tutto schermo non ha senso.
    // La barra del titolo mostra solo Riduci e Chiudi, qualunque sia l'impostazione
    // di GNOME; e se lo si ingrandisce lo stesso (doppio clic, Super+Su) torna com'era.
    let barra_titolo = gtk::HeaderBar::new();
    barra_titolo.set_decoration_layout(Some(":minimize,close"));
    // L'icona di Rustabile in alto a sinistra.
    let icona = gtk::Image::from_icon_name(APP_ID);
    icona.set_pixel_size(20);
    icona.set_margin_start(4);
    barra_titolo.pack_start(&icona);
    finestra.set_titlebar(Some(&barra_titolo));
    finestra.connect_maximized_notify(|w| {
        if w.is_maximized() {
            w.unmaximize();
        }
    });

    // Aprendo il pannello la finestra si allunga; chiudendolo torna compatta.
    let (t, w, s) = (tendina.clone(), finestra.clone(), stato.clone());
    mostra_playlist.connect_toggled(move |b| {
        let aperta = b.is_active();
        t.set_vexpand(aperta);
        t.set_reveal_child(aperta);
        let mut stato = s.borrow_mut();
        stato.impostazioni.mostra_playlist = aperta;
        stato.impostazioni.salva();
        if !aperta {
            let w = w.clone();
            glib::timeout_add_local_once(Duration::from_millis(260), move || {
                w.set_default_size(w.width(), 1);
            });
        }
    });
    if stato.borrow().impostazioni.mostra_playlist {
        mostra_playlist.set_active(true);
    }

    // Messaggi di GStreamer: a fine brano si passa al successivo, i tag aggiornano il titolo.
    let bus = playbin.bus().expect("playbin senza bus");
    let s = stato.clone();
    let guardia = bus
        .add_watch_local(move |_, messaggio| {
            match messaggio.view() {
                gst::MessageView::Eos(..) => s.borrow_mut().avanti(),
                // Il brano è pronto: ora si può saltare al punto di prima.
                gst::MessageView::AsyncDone(..) => {
                    let mut stato = s.borrow_mut();
                    stato.errori = 0;
                    if let Some(secondi) = stato.salta_a.take() {
                        if !stato.qualita.radio {
                            stato.vai_a(secondi as f64);
                        }
                    }
                }
                gst::MessageView::Error(errore) => {
                    eprintln!("Errore di riproduzione: {}", errore.error());
                    s.borrow_mut().errore();
                }
                gst::MessageView::Tag(tag) => s.borrow_mut().mostra_tag(&tag.tags()),
                gst::MessageView::Element(e) => {
                    if let Some(dati) = e.structure() {
                        s.borrow().vu.ricevi(dati);
                    }
                }
                _ => {}
            }
            glib::ControlFlow::Continue
        })
        .expect("impossibile ascoltare il bus di GStreamer");
    stato.borrow_mut()._guardia_bus = Some(guardia);

    // --- Pulsanti -------------------------------------------------------------
    let s = stato.clone();
    pulsante_play.connect_clicked(move |_| s.borrow_mut().play_pausa());
    let s = stato.clone();
    ferma.connect_clicked(move |_| s.borrow_mut().ferma());
    let s = stato.clone();
    avanti.connect_clicked(move |_| s.borrow_mut().avanti());
    let s = stato.clone();
    indietro.connect_clicked(move |_| s.borrow_mut().indietro());

    let p = playbin.clone();
    volume.connect_value_changed(move |v| p.set_property("volume", v.value()));

    // `change-value` scatta solo quando è l'utente a spostare la barra,
    // non quando la aggiorniamo noi dal timer.
    let s = stato.clone();
    barra.connect_change_value(move |_, _, valore| {
        s.borrow().vai_a(valore);
        glib::Propagation::Proceed
    });

    // --- Trascinamento di file, cartelle, playlist e link ---------------------
    // Accettiamo sia elenchi di file (Nautilus) sia testo (un link da un browser).
    let destinazione = gtk::DropTarget::new(glib::Type::INVALID, gdk::DragAction::COPY);
    destinazione.set_types(&[gdk::FileList::static_type(), String::static_type()]);
    let s = stato.clone();
    destinazione.connect_drop(move |_, valore, _, _| {
        let file = if let Ok(lista) = valore.get::<gdk::FileList>() {
            lista.files()
        } else if let Ok(testo) = valore.get::<String>() {
            file_da_testo(&testo)
        } else {
            return false;
        };
        let mut nuove = Vec::new();
        for f in &file {
            raccogli(f, &mut nuove);
        }
        if nuove.is_empty() {
            return false;
        }
        let mut stato = s.borrow_mut();
        if stato.impostazioni.trascina_suona {
            stato.aggiungi_e_suona(nuove);
        } else {
            stato.aggiungi(nuove);
        }
        true
    });
    finestra.add_controller(destinazione);

    // --- Timer: aggiorna tempo e barra due volte al secondo -------------------
    let s = stato.clone();
    glib::timeout_add_local(Duration::from_millis(500), move || {
        let stato = s.borrow();
        stato.aggiorna_tempo();
        // Le durate lette in sottofondo compaiono man mano.
        if stato.segno.durate.raccogli() {
            stato.segno.mostra_durate();
        }
        glib::ControlFlow::Continue
    });

    // Il VU meter si muove più spesso del resto, circa 30 volte al secondo.
    let s = stato.clone();
    glib::timeout_add_local(Duration::from_millis(33), move || {
        let stato = s.borrow();
        let posizione = stato
            .sta_suonando()
            .then(|| stato.playbin.query_position::<gst::ClockTime>())
            .flatten();
        stato.vu.aggiorna(posizione);
        glib::ControlFlow::Continue
    });

    // La sessione si salva anche ogni tanto: allo spegnimento la finestra può non chiudersi.
    let s = stato.clone();
    glib::timeout_add_seconds_local(15, move || {
        let stato = s.borrow();
        if stato.sta_suonando() {
            stato.salva_sessione();
        }
        glib::ControlFlow::Continue
    });

    // Alla chiusura fermiamo l'audio e ricordiamo volume e sessione.
    let s = stato.clone();
    finestra.connect_close_request(move |_| {
        s.borrow().salva_sessione();
        let _ = playbin.set_state(gst::State::Null);
        let mut stato = s.borrow_mut();
        stato.impostazioni.volume = volume.value();
        stato.impostazioni.salva();
        glib::Propagation::Proceed
    });

    (finestra, stato)
}

fn carica_stile() {
    let provider = gtk::CssProvider::new();
    provider.load_from_string(include_str!("stile.css"));
    if let Some(display) = gdk::Display::default() {
        gtk::style_context_add_provider_for_display(
            &display,
            &provider,
            gtk::STYLE_PROVIDER_PRIORITY_APPLICATION,
        );
        registra_icone(&display);
    }
}

/// Le icone nostre (la radio) sono dentro il programma: all'avvio le scriviamo
/// nella cache e diciamo al tema di icone di cercarle lì. Così funzionano
/// ovunque sia installato Rustabile, e GTK le colora come le altre icone simboliche.
fn registra_icone(display: &gdk::Display) {
    let base = glib::user_cache_dir().join("rustabile").join("icone");
    let cartella = base.join("hicolor").join("scalable").join("actions");
    let file = cartella.join("rustabile-radio-symbolic.svg");
    let contenuto = include_str!("../data/icons/rustabile-radio-symbolic.svg");
    if std::fs::read_to_string(&file).ok().as_deref() != Some(contenuto) {
        let _ = std::fs::create_dir_all(&cartella);
        let _ = std::fs::write(&file, contenuto);
    }
    // L'icona dell'app, per la finestra e per "Informazioni".
    let app = base.join("hicolor").join("scalable").join("apps");
    let file_app = app.join(format!("{APP_ID}.svg"));
    let icona_app = include_str!("../data/icons/io.github.andreae75.Rustabile.svg");
    if std::fs::read_to_string(&file_app).ok().as_deref() != Some(icona_app) {
        let _ = std::fs::create_dir_all(&app);
        let _ = std::fs::write(&file_app, icona_app);
    }
    gtk::IconTheme::for_display(display).add_search_path(&base);
    gtk::Window::set_default_icon_name(APP_ID);
}

fn main() -> glib::ExitCode {
    gst::init().expect("impossibile inizializzare GStreamer");

    // HANDLES_OPEN: accettiamo file da riga di comando e da "Apri con" di Nautilus.
    // GApplication garantisce una sola istanza: se Rustabile è già aperto, i file
    // aperti dopo arrivano alla finestra esistente invece di aprirne un'altra.
    let app = gtk::Application::builder()
        .application_id(APP_ID)
        .flags(gio::ApplicationFlags::HANDLES_OPEN)
        .build();
    app.connect_startup(|app| {
        carica_stile();
        // Canc: sposta nel Cestino il brano in corso.
        app.set_accels_for_action("win.cestina", &["Delete"]);
        app.set_accels_for_action("win.salta", &["j", "<Control>j"]);
        app.set_accels_for_action("win.info", &["<Control>i"]);
        app.set_accels_for_action("win.apri_cartella", &["<Control>o"]);
        app.set_accels_for_action("win.salva_playlist", &["<Control>s"]);
        // Comandi del lettore: scorciatoie comuni dei lettori GNOME, tasti multimediali
        // della tastiera e, per nostalgia, i tasti dei vecchi lettori (Z X C V B).
        for (azione, tasti) in [
            ("win.casuale", &["s"][..]),
            ("win.ripeti", &["r"][..]),
            (
                "win.play_pausa",
                &[
                    "space",
                    "<Control>space",
                    "AudioPlay",
                    "AudioPause",
                    "x",
                    "c",
                ][..],
            ),
            ("win.ferma", &["<Control>period", "AudioStop", "v"][..]),
            (
                "win.avanti",
                &["<Control>Right", "<Alt>Right", "AudioNext", "b"][..],
            ),
            (
                "win.indietro",
                &["<Control>Left", "<Alt>Left", "AudioPrev", "z"][..],
            ),
            ("win.volume_su", &["<Control>Up"][..]),
            ("win.volume_giu", &["<Control>Down"][..]),
        ] {
            app.set_accels_for_action(azione, tasti);
        }
    });

    let finestra: Rc<RefCell<Option<Finestra>>> = Rc::new(RefCell::new(None));
    let ottieni = {
        let finestra = finestra.clone();
        move |app: &gtk::Application| -> Finestra {
            let mut f = finestra.borrow_mut();
            let (w, s) = f.get_or_insert_with(|| costruisci_finestra(app));
            (w.clone(), s.clone())
        }
    };

    let o = ottieni.clone();
    // Aperto senza file: si ritrova la sessione di prima. Con i file no:
    // chi fa doppio clic su un brano vuole quello.
    app.connect_activate(move |app| {
        let (w, stato) = o(app);
        stato.borrow_mut().riprendi_sessione();
        w.present();
    });

    // Aprire file da fuori (doppio clic in Nautilus): li accodiamo e suona subito il primo.
    app.connect_open(move |app, file, _| {
        let (w, stato) = ottieni(app);
        let mut nuove = Vec::new();
        for f in file {
            raccogli(f, &mut nuove);
        }
        stato.borrow_mut().aggiungi_e_suona(nuove);
        w.present();
    });

    app.run()
}

#[cfg(test)]
mod test {
    use super::*;

    fn cartella_di_prova(nome: &str) -> std::path::PathBuf {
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

    #[test]
    fn cartella_in_ordine_senza_file_non_audio() {
        let d = cartella_di_prova("cartella");
        let mut voci = Vec::new();
        raccogli(&gio::File::for_path(d.join("album")), &mut voci);
        let nomi: Vec<_> = voci.iter().map(|v| v.nome.as_str()).collect();
        assert_eq!(nomi, ["01 - Uno", "02 - Due"]);
    }

    #[test]
    fn m3u_con_titoli_percorsi_relativi_e_radio() {
        let d = cartella_di_prova("m3u");
        std::fs::write(
            d.join("lista.m3u"),
            "#EXTM3U\n#EXTINF:123,Artista - Primo\nalbum/01 - Uno.mp3\n\nalbum/02 - Due.flac\n#EXTINF:-1,Radio di prova\nhttp://radio.example/stream\n",
        )
        .unwrap();
        let mut voci = Vec::new();
        raccogli(&gio::File::for_path(d.join("lista.m3u")), &mut voci);
        assert_eq!(voci.len(), 3);
        assert_eq!(voci[0].nome, "Artista - Primo");
        assert_eq!(voci[0].durata, Some(123));
        assert_eq!(voci[1].durata, None);
        assert_eq!(voci[2].durata, None);
        assert!(voci[0].uri.ends_with("album/01%20-%20Uno.mp3"));
        assert_eq!(voci[1].nome, "02 - Due");
        assert_eq!(voci[2].nome, "Radio di prova");
        assert_eq!(voci[2].uri, "http://radio.example/stream");
    }

    #[test]
    fn pls_con_titoli() {
        let d = cartella_di_prova("pls");
        std::fs::write(
            d.join("radio.pls"),
            "[playlist]\nFile1=http://radio.example/a\nTitle1=Radio A\nFile2=http://radio.example/b\nNumberOfEntries=2\n",
        )
        .unwrap();
        let mut voci = Vec::new();
        raccogli(&gio::File::for_path(d.join("radio.pls")), &mut voci);
        assert_eq!(voci.len(), 2);
        assert_eq!(voci[0].nome, "Radio A");
        assert_eq!(voci[1].uri, "http://radio.example/b");
    }
}

#[cfg(test)]
mod test_dettagli {
    use super::*;

    #[test]
    fn frequenze_bit_e_nomi() {
        assert_eq!(khz(44100), "44,1 kHz");
        assert_eq!(khz(96000), "96 kHz");
        assert_eq!(bit("S16LE"), Some(16));
        assert_eq!(bit("S24_32LE"), Some(24));
        assert_eq!(bit("F32LE"), None);
        let q = Qualita {
            codec: Some("Free Lossless Audio Codec (FLAC)".into()),
            ..Default::default()
        };
        assert_eq!(q.formato(), "FLAC");
        assert!(q.senza_perdita());
    }
}

#[cfg(test)]
mod test_togli_da_playlist {
    use super::*;

    fn cartella(nome: &str) -> std::path::PathBuf {
        let d = std::env::temp_dir().join(format!("rustabile-togli-{nome}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    fn uri(d: &Path, nome: &str) -> String {
        gio::File::for_path(d.join(nome)).uri().to_string()
    }

    #[test]
    fn m3u_toglie_voce_e_extinf() {
        let d = cartella("m3u");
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
        let d = cartella("pls");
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
    fn sola_lettura_resta_com_e() {
        let d = cartella("solalettura");
        let lista = d.join("lista.m3u");
        std::fs::write(&lista, "01 Uno.mp3\n").unwrap();
        let mut permessi = std::fs::metadata(&lista).unwrap().permissions();
        permessi.set_readonly(true);
        std::fs::set_permissions(&lista, permessi).unwrap();
        assert!(!togli_da_playlist(&lista, &uri(&d, "01 Uno.mp3")));
        assert_eq!(std::fs::read_to_string(&lista).unwrap(), "01 Uno.mp3\n");
    }
}

#[cfg(test)]
mod test_griglia {
    use super::*;

    #[test]
    fn testo_di_numero_e_durata() {
        assert_eq!(numero_o_segno(0, false), "1");
        assert_eq!(numero_o_segno(0, true), "▶");
        assert_eq!(testo_durata(None), "");
        assert_eq!(testo_durata(Some(7)), "0:07");
        assert_eq!(testo_durata(Some(205)), "3:25");
        assert_eq!(testo_durata(Some(3723)), "1:02:03");
    }
}

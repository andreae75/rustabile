//! La finestra: stato del lettore, comandi e disegno. Come quella di Windows,
//! con la barra dei menu del Mac al posto del menu nella finestra.

use std::cell::RefCell;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use objc2::rc::Retained;
use objc2::runtime::{AnyObject, NSObject, NSObjectProtocol, ProtocolObject};
use objc2::{MainThreadOnly, define_class, msg_send, sel};
use objc2_app_kit::{NSLayoutConstraint, NSMenu, NSTextAlignment, NSTextFieldCell, NSStackViewDistribution, 
    NSAlert, NSApplication, NSApplicationDelegate, NSBackingStoreType, NSButton, NSButtonType, NSControlStateValueOff,
    NSControlStateValueOn, NSEvent, NSEventModifierFlags, NSFont, NSFontWeightBold, NSLayoutAttribute,
    NSLayoutConstraintOrientation, NSLineBreakMode, NSMenuItem, NSPopUpButton, NSSavePanel, NSScrollView, NSSlider,
    NSStackView, NSTableColumn, NSTableView, NSTableViewDataSource, NSTextField, NSView, NSWindow, NSWindowStyleMask,
};
use objc2_foundation::{MainThreadMarker, NSArray, NSNotification, NSPoint, NSRect, NSSize, NSString, NSURL};
use rustabile_nucleo::lingua::{self, Lingua};
use rustabile_nucleo::ordine::Giro;
use rustabile_nucleo::voci::{self, percorso, uri_da_percorso};
use rustabile_nucleo::colonne;
use rustabile_nucleo::{Coda, Impostazioni, Qualita, Testo, Voce, mm_ss, t};
use rustbox::mac::{self as rb, Barra, Bersaglio, Voce as VoceMenu, ns};

use crate::audio::Audio;
use crate::vu::Vu;

const CODICI_LINGUA: [&str; 7] = ["auto", "it", "en", "de", "es", "fr", "pt"];
const LARGHEZZA: f64 = 600.0;
/// Oltre questo numero di voci l'elenco scorre.
/// L'elenco della playlist si apre alto così; poi si allarga trascinando la finestra.
const VOCI_A_VISTA: usize = 12;
/// Più basso di così l'elenco non va.
const VOCI_MINIME: usize = 3;
const ALTEZZA_VOCE: f64 = 22.0;

/// Il contenuto di un file o di un indirizzo (per le playlist online).
fn leggi(uri: &str) -> Option<Vec<u8>> {
    if let Some(p) = percorso(uri) {
        return std::fs::read(p).ok();
    }
    let uscita = std::process::Command::new("/usr/bin/curl")
        .args(["-sfL", "--max-time", "15", uri])
        .output()
        .ok()?;
    uscita.status.success().then_some(uscita.stdout)
}

fn raccogli_tutti(uri: &[String]) -> Vec<Voce> {
    let mut nuove = Vec::new();
    for u in uri {
        voci::raccogli(u, &leggi, &mut nuove);
    }
    nuove
}

struct Viste {
    finestra: Retained<NSWindow>,
    tempo: Retained<NSTextField>,
    titolo: Retained<NSTextField>,
    dettagli: Retained<NSTextField>,
    vu: Retained<Vu>,
    barra: Retained<NSSlider>,
    casuale: Retained<NSButton>,
    ripeti: Retained<NSButton>,
    play: Retained<NSButton>,
    volume: Retained<NSSlider>,
    riga_radio: Retained<NSStackView>,
    indirizzo: Retained<NSTextField>,
    pannello: Retained<NSStackView>,
    scorrimento: Retained<NSScrollView>,
    tabella: Retained<NSTableView>,
    /// L'altezza dell'elenco: debole, così trascinando la finestra vince lei.
    altezza_lista: Retained<NSLayoutConstraint>,
    brani: Retained<NSTextField>,
    tutto: Retained<NSStackView>,
}

struct Rustabile {
    audio: Audio,
    coda: Coda,
    qualita: Qualita,
    impostazioni: Impostazioni,
    titolo: String,
    dettagli: String,
    durata: Option<f64>,
    avviso: Option<(String, Instant)>,
    giro: Giro,
    prossimo_id: u64,
    /// Errori di riproduzione di fila: con "ripeti" evitano di girare a vuoto.
    errori: usize,
    /// Il volume cambiato si salva al giro successivo del timer.
    da_salvare: bool,
    v: Viste,
    /// Quanto è alta la finestra adesso: cambia solo quando cambia quello che si vede.
    forma: (bool, bool),
}

thread_local! {
    static STATO: RefCell<Option<Rustabile>> = const { RefCell::new(None) };
    /// Le righe dell'elenco, lette dalla tabella senza toccare lo stato.
    /// Le voci della griglia e quella che sta suonando: la tabella chiede una
    /// cella alla volta, colonna per colonna.
    static RIGHE: RefCell<(Vec<Voce>, Option<usize>)> = const { RefCell::new((Vec::new(), None)) };
    /// File arrivati da fuori (Finder, Dock) prima che la finestra ci sia.
    static IN_ARRIVO: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
}

fn con<R>(f: impl FnOnce(&mut Rustabile) -> R) -> Option<R> {
    STATO.with_borrow_mut(|s| s.as_mut().map(f))
}

/// Cartelle e playlist si leggono fuori dalla finestra: possono essere lunghe o in rete.
fn aggiungi_in_sottofondo(uri: Vec<String>, suona: bool) {
    if uri.is_empty() {
        return;
    }
    con(|r| {
        r.dettagli = t(Testo::Caricamento).into();
        r.avviso = Some((r.dettagli.clone(), Instant::now() + Duration::from_secs(3600)));
        r.mostra();
    });
    std::thread::spawn(move || {
        let nuove = raccogli_tutti(&uri);
        rb::sul_principale(move || {
            con(|r| {
                r.avviso = None;
                r.dettagli.clear();
                r.aggiungi(nuove, suona);
                r.mostra();
            });
        });
    });
}

impl Rustabile {
    fn suona(&mut self, indice: usize) {
        let Some(voce) = self.coda.voci.get(indice) else { return };
        let (uri, id, tratto) = (voce.uri.clone(), voce.id, voce.tratto);
        self.giro.segna(id);
        self.coda.corrente = Some(indice);
        self.v.vu.azzera();
        self.titolo = self.coda.testo_riga(indice);
        self.qualita = Qualita::per(&uri);
        self.dettagli.clear();
        self.durata = None;
        if let Err(e) = self.audio.suona(&uri, tratto) {
            self.avvisa(e);
        }
        self.aggiorna_elenco();
    }

    fn ferma(&mut self) {
        self.audio.chiudi();
        self.v.vu.azzera();
        self.durata = None;
    }

    fn play_pausa(&mut self) {
        match self.coda.corrente {
            None if !self.coda.voci.is_empty() => {
                self.giro.ricomincia();
                self.suona(0);
            }
            None => {}
            Some(i) if !self.audio.aperto() => self.suona(i),
            Some(_) if self.audio.sta_suonando() => self.audio.pausa(),
            Some(_) => self.audio.riprendi(),
        }
    }

    /// Il brano che segue, secondo "casuale" e "ripeti".
    fn successivo(&mut self, da: Option<usize>) -> Option<usize> {
        let ids: Vec<u64> = self.coda.voci.iter().map(|v| v.id).collect();
        self.giro
            .avanti(&ids, da, self.impostazioni.casuale, self.impostazioni.ripeti, |n| fastrand::usize(0..n))
    }

    fn avanti(&mut self) {
        let Some(i) = self.coda.corrente else { return };
        let id = self.coda.voci.get(i).map(|v| v.id);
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
                self.coda.corrente = None;
                self.aggiorna_elenco();
            }
        }
    }

    /// Un brano che non parte si salta; se non ne parte nessuno, ci si ferma.
    fn errore(&mut self) {
        self.errori += 1;
        if self.errori >= self.coda.voci.len() {
            self.errori = 0;
            self.ferma();
        } else {
            self.avanti();
        }
    }

    /// Come nei vecchi lettori: se il brano è avanti più di 3 secondi ricomincia,
    /// altrimenti torna al brano precedente.
    fn indietro(&mut self) {
        let Some(i) = self.coda.corrente else { return };
        if self.audio.posizione() > 3.0 {
            self.audio.vai_a(0.0);
            return;
        }
        let ids: Vec<u64> = self.coda.voci.iter().map(|v| v.id).collect();
        match self.giro.indietro(&ids, i, self.impostazioni.casuale, self.impostazioni.ripeti) {
            Some(prima) => self.suona(prima),
            None => self.audio.vai_a(0.0),
        }
    }

    fn cambia_volume(&mut self, v: f64) {
        let v = v.clamp(0.0, 1.0);
        if (v - self.impostazioni.volume).abs() > 0.001 {
            self.impostazioni.volume = v;
            self.audio.volume(v);
            self.da_salvare = true;
        }
    }

    fn aggiungi(&mut self, nuove: Vec<Voce>, suona: bool) {
        if nuove.is_empty() {
            return;
        }
        let prima_nuova = self.coda.voci.len();
        let mut nuove = nuove;
        for voce in &mut nuove {
            self.prossimo_id += 1;
            voce.id = self.prossimo_id;
        }
        self.coda.voci.extend(nuove);
        self.aggiorna_elenco();
        if suona || self.coda.corrente.is_none() {
            self.suona(prima_nuova);
        }
    }

    fn svuota(&mut self) {
        self.ferma();
        self.giro.ricomincia();
        self.coda.svuota();
        self.titolo = t(Testo::TrascinaQui).into();
        self.dettagli.clear();
        self.aggiorna_elenco();
    }

    /// Sposta nel Cestino il file del brano in corso, lo toglie dalla playlist e
    /// passa al successivo. Una radio non è un file: la togliamo solo dalla playlist.
    /// Nemmeno una traccia di .cue: il suo file contiene tutto il disco.
    fn cestina(&mut self) {
        let Some(i) = self.coda.corrente else { return };
        let Voce { uri, nome, origine, tratto, .. } = self.coda.voci[i].clone();
        self.audio.chiudi();
        let mut da_dove = String::new();
        let messaggio = if tratto.is_some() { Testo::ToltoDalDisco } else { Testo::SpostatoNelCestino };
        if let Some(p) = percorso(&uri).filter(|_| tratto.is_none()) {
            let url = NSURL::fileURLWithPath(&ns(&p.to_string_lossy()));
            if let Err(e) =
                objc2_foundation::NSFileManager::defaultManager().trashItemAtURL_resultingItemURL_error(&url, None)
            {
                self.suona(i);
                self.avvisa(format!("{} {}", t(Testo::ErroreCestino), e.localizedDescription()));
                return;
            }
            if let Some(origine) = &origine
                && voci::togli_da_playlist(origine, &uri)
                && let Some(lista) = origine.file_name()
            {
                da_dove = format!(" — {}", lista.to_string_lossy());
            }
        }
        self.coda.togli_corrente();
        let dopo = if self.impostazioni.casuale {
            self.successivo(None)
        } else if i < self.coda.voci.len() {
            Some(i)
        } else if self.impostazioni.ripeti && !self.coda.voci.is_empty() {
            Some(0)
        } else {
            None
        };
        match dopo {
            Some(dopo) => self.suona(dopo),
            None => {
                self.ferma();
                self.titolo = t(Testo::TrascinaQui).into();
            }
        }
        self.aggiorna_elenco();
        self.avvisa(format!("{} {nome}{da_dove}", t(messaggio)));
    }

    fn avvisa(&mut self, testo: impl Into<String>) {
        let testo = testo.into();
        self.dettagli = testo.clone();
        self.avviso = Some((testo, Instant::now() + Duration::from_secs(4)));
    }

    fn imposta_casuale(&mut self, acceso: bool) {
        self.impostazioni.casuale = acceso;
        // Il giro casuale comincia dal brano in corso.
        self.giro.ricomincia();
        if let Some(v) = self.coda.corrente.and_then(|i| self.coda.voci.get(i)) {
            self.giro.segna(v.id);
        }
        self.impostazioni.salva();
    }

    fn imposta_ripeti(&mut self, acceso: bool) {
        self.impostazioni.ripeti = acceso;
        self.impostazioni.salva();
    }

    /// Ogni 300 ms: fine brano ed errori, tempo, barra e dettagli.
    fn tick(&mut self) {
        if self.audio.finito() {
            self.avanti();
        } else if self.audio.errore() {
            eprintln!("Errore di riproduzione: {}", self.titolo);
            self.errore();
        }
        if self.da_salvare {
            self.da_salvare = false;
            self.impostazioni.salva();
        }
        self.mostra();
    }

    /// Le righe dell'elenco cambiate: la tabella le rilegge.
    fn aggiorna_elenco(&mut self) {
        let righe = self.coda.voci.clone();
        RIGHE.with_borrow_mut(|r| *r = (righe, self.coda.corrente));
        self.v.tabella.reloadData();
        self.v.brani.setStringValue(&ns(&lingua::brani(self.coda.voci.len())));
    }

    /// Porta la finestra al passo con lo stato.
    fn mostra(&mut self) {
        let v = &self.v;
        let aperto = self.audio.aperto();
        let posizione = if aperto { self.audio.posizione() } else { 0.0 };
        if posizione > 0.0 {
            self.errori = 0;
        }
        self.durata = if aperto { self.audio.durata().filter(|_| !self.qualita.radio) } else { None };
        let ascoltati = mm_ss(posizione as u64);
        let tempo = match (aperto, self.durata) {
            (false, _) => "00:00".to_string(),
            (true, Some(d)) => format!("{ascoltati} / {}", mm_ss(d as u64)),
            (true, None) => format!("{ascoltati}  ● LIVE"),
        };
        v.tempo.setStringValue(&ns(&tempo));
        v.titolo.setStringValue(&ns(&self.titolo));

        if let Some((testo, fino)) = &self.avviso {
            if Instant::now() < *fino {
                self.dettagli.clone_from(testo);
            } else {
                self.avviso = None;
            }
        }
        if self.avviso.is_none() && aperto {
            let audio = self.audio.decodificato();
            self.dettagli =
                self.qualita.dettagli(None, audio.frequenza, audio.canali, self.durata.map(|d| d.round() as u64));
        }
        v.dettagli.setStringValue(&ns(&self.dettagli));

        // Con una radio non si può andare avanti e indietro: barra grigia.
        v.barra.setEnabled(self.durata.is_some());
        v.barra.setMaxValue(self.durata.unwrap_or(1.0).max(1.0));
        // Mentre la si trascina la barra resta dell'utente.
        let trascinata = NSEvent::pressedMouseButtons() & 1 != 0;
        if !trascinata {
            v.barra.setDoubleValue(self.durata.map_or(0.0, |d| posizione.min(d)));
        }
        let suona = self.audio.sta_suonando();
        let (icona, descr) = if suona { ("pause.fill", t(Testo::PlayPausa)) } else { ("play.fill", t(Testo::PlayPausa)) };
        if let Some(i) = rb::simbolo(icona, descr) {
            v.play.setImage(Some(&i));
        }
        v.casuale.setState(if self.impostazioni.casuale { NSControlStateValueOn } else { NSControlStateValueOff });
        v.ripeti.setState(if self.impostazioni.ripeti { NSControlStateValueOn } else { NSControlStateValueOff });

        let mostra_playlist = self.impostazioni.mostra_playlist;
        v.pannello.setHidden(!mostra_playlist);
        let forma = (mostra_playlist, !v.riga_radio.isHidden());
        let larga = v.finestra.contentView().map_or(LARGHEZZA, |c| c.frame().size.width).max(LARGHEZZA);
        if forma != self.forma {
            // La finestra prende l'altezza del contenuto; con la playlist aperta
            // si può poi allungare, senza la playlist no.
            self.forma = forma;
            let lista = match self.impostazioni.altezza_playlist {
                0 => altezza_righe(VOCI_A_VISTA),
                h => f64::from(h).max(altezza_righe(VOCI_MINIME)),
            };
            v.altezza_lista.setConstant(lista);
            v.tutto.layoutSubtreeIfNeeded();
            let altezza = v.tutto.fittingSize().height + 20.0;
            let (minima, massima) = if mostra_playlist {
                (altezza - lista + altezza_righe(VOCI_MINIME), 100_000.0)
            } else {
                (altezza, altezza)
            };
            v.finestra.setContentMinSize(NSSize::new(LARGHEZZA, minima));
            v.finestra.setContentMaxSize(NSSize::new(100_000.0, massima));
            v.finestra.setContentSize(NSSize::new(larga, altezza));
        } else if mostra_playlist && !v.finestra.inLiveResize() {
            // Finestra allungata a mano: l'elenco ricorda la nuova altezza.
            let alta = v.scorrimento.frame().size.height.round();
            if (alta - v.altezza_lista.constant()).abs() >= 1.0 {
                v.altezza_lista.setConstant(alta);
                self.impostazioni.altezza_playlist = alta as u32;
                self.da_salvare = true;
            }
        }
    }
}

/// Le preferenze in un avviso: trascinare suona subito, la lingua.
fn preferenze(mtm: MainThreadMarker) {
    let Some(imp) = con(|r| (r.impostazioni.trascina_suona, r.impostazioni.lingua.clone())) else { return };
    let a = NSAlert::new(mtm);
    a.setMessageText(&ns(t(Testo::Preferenze)));
    a.addButtonWithTitle(&ns(t(Testo::Chiudi)));
    let pila = rb::pila(mtm, true, 6.0);
    pila.setAlignment(NSLayoutAttribute::Leading);
    let trascina =
        unsafe { NSButton::checkboxWithTitle_target_action(&ns(t(Testo::TrascinaSuona)), None, None, mtm) };
    trascina.setState(if imp.0 { NSControlStateValueOn } else { NSControlStateValueOff });
    pila.addArrangedSubview(&trascina);
    pila.addArrangedSubview(&rb::etichetta_a_capo(mtm, t(Testo::TrascinaSuonaSpiegazione), 300.0));
    pila.addArrangedSubview(&rb::grassetto(mtm, t(Testo::TitoloLingua), 13.0));
    pila.addArrangedSubview(&rb::etichetta_a_capo(mtm, t(Testo::LinguaSpiegazione), 300.0));
    let lingue = NSPopUpButton::new(mtm);
    for nome in [t(Testo::LinguaAutomatica), "Italiano", "English", "Deutsch", "Español", "Français", "Português"] {
        lingue.addItemWithTitle(&ns(nome));
    }
    let scelta = CODICI_LINGUA.iter().position(|c| *c == imp.1).unwrap_or(0);
    lingue.selectItemAtIndex(scelta as isize);
    pila.addArrangedSubview(&lingue);
    pila.setFrameSize(pila.fittingSize());
    a.setAccessoryView(Some(&pila));
    a.runModal();
    let trascina_suona = trascina.state() == NSControlStateValueOn;
    let lingua = CODICI_LINGUA.get(lingue.indexOfSelectedItem().max(0) as usize).unwrap_or(&"auto").to_string();
    con(|r| {
        r.impostazioni.trascina_suona = trascina_suona;
        r.impostazioni.lingua = lingua;
        r.impostazioni.salva();
    });
}

fn salva_playlist(mtm: MainThreadMarker) {
    let pannello = NSSavePanel::savePanel(mtm);
    pannello.setMessage(Some(&ns(t(Testo::SalvaPlaylist))));
    pannello.setNameFieldStringValue(&ns("playlist.m3u"));
    if pannello.runModal() != 1 {
        return;
    }
    let Some(file) = pannello.URL().and_then(|u| u.path()).map(|p| PathBuf::from(p.to_string())) else { return };
    con(|r| {
        match std::fs::write(&file, r.coda.m3u(|v| v.durata)) {
            Ok(()) => {
                let nome = file.file_name().unwrap_or_default().to_string_lossy().into_owned();
                r.avvisa(format!("{} {nome}", t(Testo::PlaylistSalvata)));
            }
            Err(e) => r.avvisa(format!("{} {e}", t(Testo::ErroreSalvataggio))),
        }
        r.mostra();
    });
}

define_class!(
    /// Lo sfondo della finestra: prende i tasti senza modificatori (spazio, S, R, frecce).
    #[unsafe(super(NSView))]
    #[thread_kind = MainThreadOnly]
    #[name = "RustabileFondo"]
    struct Fondo;

    impl Fondo {
        #[unsafe(method(acceptsFirstResponder))]
        fn accetta(&self) -> bool {
            true
        }

        #[unsafe(method(keyDown:))]
        fn tasto(&self, evento: &NSEvent) {
            let testo = evento.charactersIgnoringModifiers().map(|s| s.to_string()).unwrap_or_default();
            let fatto = con(|r| {
                match (evento.keyCode(), testo.to_ascii_lowercase().as_str()) {
                    (49, _) => r.play_pausa(),
                    (126, _) => r.cambia_volume(r.impostazioni.volume + 0.05),
                    (125, _) => r.cambia_volume(r.impostazioni.volume - 0.05),
                    (123, _) => r.indietro(),
                    (124, _) => r.avanti(),
                    (_, "s") => r.imposta_casuale(!r.impostazioni.casuale),
                    (_, "r") => r.imposta_ripeti(!r.impostazioni.ripeti),
                    _ => return false,
                }
                r.v.volume.setDoubleValue(r.impostazioni.volume * 100.0);
                r.mostra();
                true
            });
            if fatto != Some(true) {
                unsafe {
                    let _: () = msg_send![super(self), keyDown: evento];
                }
            }
        }
    }
);

impl Fondo {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

define_class!(
    /// Il delegato dell'applicazione, la fonte dell'elenco e il destinatario dei comandi.
    #[unsafe(super(NSObject))]
    #[thread_kind = MainThreadOnly]
    #[name = "RustabileMac"]
    struct Delegato;

    unsafe impl NSObjectProtocol for Delegato {}

    unsafe impl NSApplicationDelegate for Delegato {
        #[unsafe(method(applicationDidFinishLaunching:))]
        fn avviata(&self, _: &NSNotification) {
            crea_finestra(self);
            NSApplication::sharedApplication(self.mtm()).activate();
            let mut arrivati = IN_ARRIVO.with_borrow_mut(std::mem::take);
            arrivati.extend(
                std::env::args_os()
                    .skip(1)
                    .filter(|a| !a.to_string_lossy().starts_with("-psn"))
                    .map(|a| voci::uri_da_testo(&a.to_string_lossy())),
            );
            aggiungi_in_sottofondo(arrivati, true);
        }

        #[unsafe(method(application:openURLs:))]
        fn apri_url(&self, _: &NSApplication, url: &NSArray<NSURL>) {
            // Più file aperti insieme dal Finder arrivano tutti qui, in una volta.
            let mut uri: Vec<String> = url
                .iter()
                .filter_map(|u| u.path())
                .map(|p| uri_da_percorso(&PathBuf::from(p.to_string())))
                .collect();
            uri.sort();
            if STATO.with_borrow(Option::is_some) {
                aggiungi_in_sottofondo(uri, true);
            } else {
                IN_ARRIVO.with_borrow_mut(|a| a.extend(uri));
            }
        }

        #[unsafe(method(applicationShouldTerminateAfterLastWindowClosed:))]
        fn chiudi_con_finestra(&self, _: &NSApplication) -> bool {
            true
        }
    }

    unsafe impl NSTableViewDataSource for Delegato {
        #[unsafe(method(numberOfRowsInTableView:))]
        fn quante(&self, _: &NSTableView) -> isize {
            RIGHE.with_borrow(|r| r.0.len() as isize)
        }

        #[unsafe(method_id(tableView:objectValueForTableColumn:row:))]
        fn valore(&self, _: &NSTableView, colonna: Option<&NSTableColumn>, riga: isize) -> Option<Retained<AnyObject>> {
            let quale = colonna.map(|c| c.identifier().to_string()).unwrap_or_default();
            RIGHE.with_borrow(|(righe, corrente)| {
                let i = riga as usize;
                let testo = colonne::valore(&quale, righe.get(i)?, i, *corrente == Some(i));
                Some(Retained::into_super(Retained::into_super(NSString::from_str(&testo))))
            })
        }
    }

    impl Delegato {
        #[unsafe(method(tick:))]
        fn tick(&self, _: Option<&AnyObject>) {
            con(Rustabile::tick);
        }

        #[unsafe(method(vu:))]
        fn vu(&self, _: Option<&AnyObject>) {
            con(|r| r.v.vu.passo(r.audio.livelli()));
        }

        #[unsafe(method(playPausa:))]
        fn play_pausa(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.play_pausa();
                r.mostra();
            });
        }

        #[unsafe(method(ferma:))]
        fn ferma(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.ferma();
                r.mostra();
            });
        }

        #[unsafe(method(avanti:))]
        fn avanti(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.avanti();
                r.mostra();
            });
        }

        #[unsafe(method(indietro:))]
        fn indietro(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.indietro();
                r.mostra();
            });
        }

        #[unsafe(method(volumeSu:))]
        fn volume_su(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.cambia_volume(r.impostazioni.volume + 0.05);
                r.v.volume.setDoubleValue(r.impostazioni.volume * 100.0);
            });
        }

        #[unsafe(method(volumeGiu:))]
        fn volume_giu(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.cambia_volume(r.impostazioni.volume - 0.05);
                r.v.volume.setDoubleValue(r.impostazioni.volume * 100.0);
            });
        }

        #[unsafe(method(barra:))]
        fn barra(&self, mittente: Option<&AnyObject>) {
            let Some(m) = mittente else { return };
            let valore: f64 = unsafe { msg_send![m, doubleValue] };
            con(|r| {
                if r.durata.is_some() {
                    r.audio.vai_a(valore);
                }
            });
        }

        #[unsafe(method(volume:))]
        fn volume(&self, mittente: Option<&AnyObject>) {
            let Some(m) = mittente else { return };
            let valore: f64 = unsafe { msg_send![m, doubleValue] };
            con(|r| r.cambia_volume(valore / 100.0));
        }

        #[unsafe(method(casuale:))]
        fn casuale(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.imposta_casuale(!r.impostazioni.casuale);
                r.mostra();
            });
        }

        #[unsafe(method(ripeti:))]
        fn ripeti(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.imposta_ripeti(!r.impostazioni.ripeti);
                r.mostra();
            });
        }

        #[unsafe(method(mostraPlaylist:))]
        fn mostra_playlist(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.impostazioni.mostra_playlist = !r.impostazioni.mostra_playlist;
                r.impostazioni.salva();
                r.mostra();
            });
        }

        #[unsafe(method(mostraRadio:))]
        fn mostra_radio(&self, _: Option<&AnyObject>) {
            con(|r| {
                let nascosta = r.v.riga_radio.isHidden();
                r.v.riga_radio.setHidden(!nascosta);
                if nascosta {
                    r.v.finestra.makeFirstResponder(Some(&r.v.indirizzo));
                }
                r.mostra();
            });
        }

        #[unsafe(method(ascoltaRadio:))]
        fn ascolta_radio(&self, _: Option<&AnyObject>) {
            let testo = con(|r| {
                let testo = r.v.indirizzo.stringValue().to_string().trim().to_string();
                if !testo.is_empty() {
                    r.v.indirizzo.setStringValue(&ns(""));
                    r.v.riga_radio.setHidden(true);
                }
                testo
            });
            // Una radio aggiunta a mano parte subito.
            if let Some(testo) = testo.filter(|t| !t.is_empty()) {
                aggiungi_in_sottofondo(vec![voci::uri_da_testo(&testo)], true);
            }
        }

        #[unsafe(method(suonaRiga:))]
        fn suona_riga(&self, _: Option<&AnyObject>) {
            con(|r| {
                let riga = r.v.tabella.clickedRow();
                if riga >= 0 {
                    r.suona(riga as usize);
                    r.mostra();
                }
            });
        }

        /// Il menu dell'intestazione: accende o spegne una colonna.
        #[unsafe(method(scegliColonna:))]
        fn scegli_colonna(&self, voce: Option<&NSMenuItem>) {
            let Some(voce) = voce else { return };
            let Some(c) = colonne::COLONNE.get(voce.tag() as usize) else { return };
            con(|r| {
                let scelte = &mut r.impostazioni.colonne;
                if let Some(i) = scelte.iter().position(|s| s == c.id) {
                    // Almeno una colonna resta.
                    if scelte.len() > 1 {
                        scelte.remove(i);
                    }
                } else {
                    scelte.push(c.id.to_string());
                }
                mostra_colonne(&r.v.tabella, &r.impostazioni.colonne);
                if let Some(menu) = unsafe { voce.menu() } {
                    segna_colonne(&menu, &r.impostazioni.colonne);
                }
                r.impostazioni.salva();
            });
        }

        #[unsafe(method(svuota:))]
        fn svuota(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.svuota();
                r.mostra();
            });
        }

        #[unsafe(method(cestina:))]
        fn cestina(&self, _: Option<&AnyObject>) {
            con(|r| {
                r.cestina();
                r.mostra();
            });
        }

        #[unsafe(method(apriCartella:))]
        fn apri_cartella(&self, _: Option<&AnyObject>) {
            if let Some(c) = rb::scegli_cartella(self.mtm(), t(Testo::ApriCartella)) {
                aggiungi_in_sottofondo(vec![uri_da_percorso(&c)], true);
            }
        }

        #[unsafe(method(salvaPlaylist:))]
        fn salva_playlist(&self, _: Option<&AnyObject>) {
            salva_playlist(self.mtm());
        }

        #[unsafe(method(preferenze:))]
        fn preferenze(&self, _: Option<&AnyObject>) {
            preferenze(self.mtm());
        }

        #[unsafe(method(primoPiano:))]
        fn primo_piano(&self, mittente: Option<&AnyObject>) {
            con(|r| {
                r.impostazioni.in_primo_piano = !r.impostazioni.in_primo_piano;
                r.v.finestra.setLevel(if r.impostazioni.in_primo_piano { 3 } else { 0 });
                r.impostazioni.salva();
            });
            if let Some(voce) = mittente.and_then(|m| m.downcast_ref::<NSMenuItem>()) {
                let acceso = con(|r| r.impostazioni.in_primo_piano).unwrap_or(false);
                voce.setState(if acceso { NSControlStateValueOn } else { NSControlStateValueOff });
            }
        }
    }
);

impl Delegato {
    fn new(mtm: MainThreadMarker) -> Retained<Self> {
        let this = Self::alloc(mtm).set_ivars(());
        unsafe { msg_send![super(this), init] }
    }
}

/// Un'etichetta su una riga sola, che si accorcia con i puntini.
fn riga(mtm: MainThreadMarker, misura: f64) -> Retained<NSTextField> {
    let e = rb::etichetta(mtm, "");
    e.setFont(Some(&NSFont::systemFontOfSize(misura)));
    e.setLineBreakMode(NSLineBreakMode::ByTruncatingTail);
    e.setContentCompressionResistancePriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    e
}

fn interruttore(mtm: MainThreadMarker, d: &Delegato, icona: &str, descrizione: &str, azione: objc2::runtime::Sel) -> Retained<NSButton> {
    let p = rb::pulsante_icona(mtm, icona, descrizione, Some(d), azione, 0);
    p.setButtonType(NSButtonType::PushOnPushOff);
    p.setBordered(true);
    p.setBezelStyle(objc2_app_kit::NSBezelStyle::Toolbar);
    p
}

/// Mostra le colonne scelte e nasconde le altre.
fn mostra_colonne(tabella: &NSTableView, scelte: &[String]) {
    for colonna in tabella.tableColumns() {
        let id = colonna.identifier().to_string();
        colonna.setHidden(!scelte.contains(&id));
    }
    tabella.sizeLastColumnToFit();
}

/// Il segno di spunta accanto alle colonne a vista, nel menu dell'intestazione.
fn segna_colonne(menu: &NSMenu, scelte: &[String]) {
    for (i, c) in colonne::COLONNE.iter().enumerate() {
        if let Some(voce) = menu.itemWithTag(i as isize) {
            let acceso = scelte.iter().any(|s| s == c.id);
            voce.setState(if acceso { NSControlStateValueOn } else { NSControlStateValueOff });
        }
    }
}

/// Quanto è alto l'elenco con `n` righe a vista.
fn altezza_righe(n: usize) -> f64 {
    n as f64 * (ALTEZZA_VOCE + 2.0) + 4.0
}

fn crea_finestra(d: &Delegato) {
    let mtm = d.mtm();
    let dest: Option<&AnyObject> = Some(d);
    let impostazioni = Impostazioni::carica();

    let finestra = unsafe {
        NSWindow::initWithContentRect_styleMask_backing_defer(
            NSWindow::alloc(mtm),
            NSRect::new(NSPoint::new(0.0, 0.0), NSSize::new(LARGHEZZA, 200.0)),
            NSWindowStyleMask::Titled
                | NSWindowStyleMask::Closable
                | NSWindowStyleMask::Miniaturizable
                | NSWindowStyleMask::Resizable,
            NSBackingStoreType::Buffered,
            false,
        )
    };
    unsafe { finestra.setReleasedWhenClosed(false) };
    finestra.setTitle(&ns("Rustabile"));

    let tempo = riga(mtm, 24.0);
    tempo.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(24.0, unsafe { NSFontWeightBold })));
    let titolo = riga(mtm, 13.0);
    let dettagli = riga(mtm, 11.0);
    let vu = Vu::new(mtm);
    rb::misura(&vu, Some(Vu::larghezza()), Some(2.0 * crate::vu::ALTA + 2.0));

    let barra = unsafe { NSSlider::sliderWithValue_minValue_maxValue_target_action(0.0, 0.0, 1.0, dest, Some(sel!(barra:)), mtm) };
    barra.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    let casuale = interruttore(mtm, d, "shuffle", &format!("{} (S)", t(Testo::Casuale)), sel!(casuale:));
    let ripeti = interruttore(mtm, d, "repeat", &format!("{} (R)", t(Testo::Ripeti)), sel!(ripeti:));
    let riga_barra = rb::pila(mtm, false, 4.0);
    riga_barra.addArrangedSubview(&barra);
    riga_barra.addArrangedSubview(&casuale);
    riga_barra.addArrangedSubview(&ripeti);

    let pulsante = |icona: &str, descrizione: String, azione| rb::pulsante_icona(mtm, icona, &descrizione, dest, azione, 0);
    let play = pulsante("play.fill", format!("{} ({})", t(Testo::PlayPausa), t(Testo::TastoSpazio)), sel!(playPausa:));
    let volume = unsafe {
        NSSlider::sliderWithValue_minValue_maxValue_target_action(
            (impostazioni.volume * 100.0).round(),
            0.0,
            100.0,
            dest,
            Some(sel!(volume:)),
            mtm,
        )
    };
    rb::misura(&volume, Some(110.0), None);
    let comandi = rb::pila(mtm, false, 8.0);
    for p in [
        pulsante("backward.fill", format!("{} (←)", t(Testo::Indietro)), sel!(indietro:)),
        play.clone(),
        pulsante("stop.fill", format!("{} (⌘.)", t(Testo::Stop)), sel!(ferma:)),
        pulsante("forward.fill", format!("{} (→)", t(Testo::Avanti)), sel!(avanti:)),
        pulsante("list.bullet", t(Testo::MostraPlaylist).into(), sel!(mostraPlaylist:)),
        pulsante("globe", t(Testo::AggiungiRadio).into(), sel!(mostraRadio:)),
    ] {
        comandi.addArrangedSubview(&p);
    }
    comandi.addArrangedSubview(&rb::molla(mtm));
    if let Some(i) = rb::simbolo("speaker.wave.2.fill", t(Testo::Volume)) {
        let icona = objc2_app_kit::NSImageView::imageViewWithImage(&i, mtm);
        comandi.addArrangedSubview(&icona);
    }
    comandi.addArrangedSubview(&volume);

    let indirizzo = NSTextField::new(mtm);
    indirizzo.setPlaceholderString(Some(&ns(t(Testo::IndirizzoRadio))));
    indirizzo.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Horizontal);
    let ascolta = rb::pulsante(mtm, t(Testo::Ascolta), None, dest, sel!(ascoltaRadio:));
    ascolta.setKeyEquivalent(&ns("\r"));
    let riga_radio = rb::pila(mtm, false, 6.0);
    riga_radio.addArrangedSubview(&indirizzo);
    riga_radio.addArrangedSubview(&ascolta);
    riga_radio.setHidden(true);

    // L'elenco: una tabella, così regge migliaia di radio.
    // Una griglia: ci sono tutte le colonne, a vista solo quelle scelte
    // (clic destro sull'intestazione).
    let tabella = NSTableView::new(mtm);
    for c in colonne::COLONNE {
        let colonna = NSTableColumn::initWithIdentifier(NSTableColumn::alloc(mtm), &ns(c.id));
        colonna.setTitle(&ns(if c.id == "suona" { "" } else { colonne::nome(c.id) }));
        colonna.setHeaderToolTip(Some(&ns(colonne::nome(c.id))));
        colonna.setWidth(c.larga);
        colonna.setMinWidth(if c.elastica { 60.0 } else { c.larga.min(22.0) });
        colonna.setResizingMask(if c.elastica {
            objc2_app_kit::NSTableColumnResizingOptions::AutoresizingMask
                | objc2_app_kit::NSTableColumnResizingOptions::UserResizingMask
        } else {
            objc2_app_kit::NSTableColumnResizingOptions::UserResizingMask
        });
        let allineamento = if c.a_destra {
            NSTextAlignment::Right
        } else if c.id == "suona" {
            NSTextAlignment::Center
        } else {
            NSTextAlignment::Left
        };
        let cella = NSTextFieldCell::new(mtm);
        cella.setAlignment(allineamento);
        cella.setLineBreakMode(objc2_app_kit::NSLineBreakMode::ByTruncatingTail);
        if c.a_destra {
            cella.setFont(Some(&NSFont::monospacedDigitSystemFontOfSize_weight(
                NSFont::systemFontSize(),
                unsafe { objc2_app_kit::NSFontWeightRegular },
            )));
        }
        unsafe { colonna.setDataCell(&cella) };
        colonna.headerCell().setAlignment(allineamento);
        tabella.addTableColumn(&colonna);
    }
    tabella.setRowHeight(ALTEZZA_VOCE);
    tabella.setColumnAutoresizingStyle(objc2_app_kit::NSTableViewColumnAutoresizingStyle::UniformColumnAutoresizingStyle);
    // Larghezze e ordine delle colonne restano come li lasci; quali si vedono
    // lo dicono le impostazioni.
    tabella.setAutosaveName(Some(&ns("Griglia")));
    tabella.setAutosaveTableColumns(true);
    mostra_colonne(&tabella, &impostazioni.colonne);
    let menu_colonne = NSMenu::new(mtm);
    for (i, c) in colonne::COLONNE.iter().enumerate() {
        let voce = unsafe {
            NSMenuItem::initWithTitle_action_keyEquivalent(
                NSMenuItem::alloc(mtm),
                &ns(colonne::nome(c.id)),
                Some(sel!(scegliColonna:)),
                &ns(""),
            )
        };
        unsafe { voce.setTarget(dest) };
        voce.setTag(i as isize);
        menu_colonne.addItem(&voce);
    }
    if let Some(intestazione) = tabella.headerView() {
        unsafe { intestazione.setMenu(Some(&menu_colonne)) };
    }
    segna_colonne(&menu_colonne, &impostazioni.colonne);
    unsafe {
        tabella.setDataSource(Some(ProtocolObject::from_ref(d)));
        tabella.setTarget(dest);
        tabella.setDoubleAction(Some(sel!(suonaRiga:)));
    }
    let scorrimento = NSScrollView::new(mtm);
    scorrimento.setDocumentView(Some(&tabella));
    scorrimento.setHasVerticalScroller(true);
    scorrimento.setAutohidesScrollers(true);
    scorrimento.setBorderType(objc2_app_kit::NSBorderType::LineBorder);
    let brani = rb::etichetta(mtm, &lingua::brani(0));
    let piede = rb::pila(mtm, false, 12.0);
    piede.addArrangedSubview(&brani);
    piede.addArrangedSubview(&rb::molla(mtm));
    let svuota = rb::pulsante(mtm, t(Testo::Svuota), None, dest, sel!(svuota:));
    svuota.setBordered(false);
    piede.addArrangedSubview(&svuota);
    let altezza_lista = scorrimento.heightAnchor().constraintEqualToConstant(altezza_righe(VOCI_A_VISTA));
    altezza_lista.setPriority(200.0);
    altezza_lista.setActive(true);
    scorrimento
        .heightAnchor()
        .constraintGreaterThanOrEqualToConstant(altezza_righe(VOCI_MINIME))
        .setActive(true);
    scorrimento.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Vertical);
    let pannello = rb::pila(mtm, true, 4.0);
    pannello.setDistribution(NSStackViewDistribution::Fill);
    pannello.setContentHuggingPriority_forOrientation(1.0, NSLayoutConstraintOrientation::Vertical);
    pannello.addArrangedSubview(&scorrimento);
    pannello.addArrangedSubview(&piede);
    rb::stessa_larghezza(&scorrimento, &pannello);
    rb::stessa_larghezza(&piede, &pannello);

    let tutto = rb::pila(mtm, true, 4.0);
    // Allungando la finestra cresce solo l'elenco.
    tutto.setDistribution(NSStackViewDistribution::Fill);
    tutto.setAlignment(NSLayoutAttribute::Leading);
    for v in [&*tempo as &NSView, &titolo, &dettagli, &vu, &riga_barra, &comandi, &riga_radio, &pannello] {
        tutto.addArrangedSubview(v);
    }
    for v in [&*tempo as &NSView, &titolo, &dettagli, &riga_barra, &comandi, &riga_radio, &pannello] {
        rb::stessa_larghezza(v, &tutto);
    }
    tutto.setCustomSpacing_afterView(8.0, &vu);

    // Tutta la finestra accetta file, cartelle e playlist trascinati.
    let bersaglio = Bersaglio::new(mtm, |file: Vec<PathBuf>| {
        let mut uri: Vec<String> = file.iter().map(|f| uri_da_percorso(f)).collect();
        uri.sort();
        let suona = con(|r| r.impostazioni.trascina_suona).unwrap_or(true);
        aggiungi_in_sottofondo(uri, suona);
    });
    let fondo = Fondo::new(mtm);
    rb::aggancia(&fondo, &bersaglio, rb::margini(0.0));
    rb::aggancia(&tutto, &fondo, rb::margini(10.0));
    finestra.setContentView(Some(&bersaglio));
    if impostazioni.in_primo_piano {
        finestra.setLevel(3);
    }
    finestra.center();
    finestra.setFrameAutosaveName(&ns("Rustabile"));
    finestra.makeKeyAndOrderFront(None);
    finestra.makeFirstResponder(Some(&fondo));

    let mut audio = Audio::default();
    audio.volume(impostazioni.volume);
    let mut r = Rustabile {
        audio,
        coda: Coda::default(),
        qualita: Qualita::default(),
        impostazioni,
        titolo: t(Testo::TrascinaQui).into(),
        dettagli: String::new(),
        durata: None,
        avviso: None,
        giro: Giro::default(),
        prossimo_id: 0,
        errori: 0,
        da_salvare: false,
        v: Viste {
            finestra,
            tempo,
            titolo,
            dettagli,
            vu,
            barra,
            casuale,
            ripeti,
            play,
            volume,
            riga_radio,
            indirizzo,
            pannello,
            scorrimento,
            tabella,
            altezza_lista,
            brani,
            tutto,
        },
        forma: (true, true),
    };
    r.aggiorna_elenco();
    r.mostra();
    STATO.set(Some(r));
    rb::ogni(0.3, d, sel!(tick:));
    rb::ogni(1.0 / 30.0, d, sel!(vu:));
}

/// La lingua dei menu di sistema, la stessa dell'interfaccia.
fn lingua_rustbox() -> rustbox::Lingua {
    match lingua::lingua() {
        Lingua::It => rustbox::Lingua::It,
        Lingua::En => rustbox::Lingua::En,
        Lingua::De => rustbox::Lingua::De,
        Lingua::Es => rustbox::Lingua::Es,
        Lingua::Fr => rustbox::Lingua::Fr,
        Lingua::Pt => rustbox::Lingua::Pt,
    }
}

pub fn avvia() {
    let di_sistema = rb::lingua_del_mac("RUSTABILE_LINGUA").codice();
    lingua::inizializza(&Impostazioni::carica().lingua, &[di_sistema]);
    let in_primo_piano = Impostazioni::carica().in_primo_piano;
    let mtm = rb::principale();
    let d = Delegato::new(mtm);
    let freccia = |c: u32| char::from_u32(c).unwrap().to_string();
    rb::avvia(mtm, ProtocolObject::from_ref(&*d), |app| {
        let primo_piano = VoceMenu::new(t(Testo::SempreInPrimoPiano), sel!(primoPiano:), "t")
            .con(NSEventModifierFlags::Option);
        Barra::nuova(mtm, "Rustabile", lingua_rustbox(), Some(sel!(preferenze:)))
            .archivio(vec![
                VoceMenu::new(format!("{}…", t(Testo::ApriCartella)), sel!(apriCartella:), "o"),
                VoceMenu::new(format!("{}…", t(Testo::SalvaPlaylist)), sel!(salvaPlaylist:), "s"),
                VoceMenu::separatore(),
                VoceMenu::new(t(Testo::Cestina), sel!(cestina:), "\u{8}"),
            ])
            .composizione()
            .menu(
                "♪",
                vec![
                    VoceMenu::new(t(Testo::PlayPausa), sel!(playPausa:), "p"),
                    VoceMenu::new(t(Testo::Stop), sel!(ferma:), "."),
                    VoceMenu::new(t(Testo::Avanti), sel!(avanti:), &freccia(0xF703)),
                    VoceMenu::new(t(Testo::Indietro), sel!(indietro:), &freccia(0xF702)),
                    VoceMenu::separatore(),
                    VoceMenu::new(format!("{} +", t(Testo::Volume)), sel!(volumeSu:), &freccia(0xF700)),
                    VoceMenu::new(format!("{} −", t(Testo::Volume)), sel!(volumeGiu:), &freccia(0xF701)),
                    VoceMenu::separatore(),
                    VoceMenu::new(t(Testo::Casuale), sel!(casuale:), ""),
                    VoceMenu::new(t(Testo::Ripeti), sel!(ripeti:), ""),
                ],
            )
            .vista(vec![
                VoceMenu::new(t(Testo::MostraPlaylist), sel!(mostraPlaylist:), "l"),
                VoceMenu::new(t(Testo::AggiungiRadio), sel!(mostraRadio:), "u"),
                VoceMenu::separatore(),
                primo_piano,
            ])
            .finestra()
            .installa(app);
        // La spunta di «sempre in primo piano» come all'ultima chiusura.
        if in_primo_piano
            && let Some(menu) = app.mainMenu()
        {
            for voce in menu.itemArray().iter() {
                if let Some(sotto) = voce.submenu() {
                    for v in sotto.itemArray().iter() {
                        if v.action() == Some(sel!(primoPiano:)) {
                            v.setState(NSControlStateValueOn);
                        }
                    }
                }
            }
        }
    });
}

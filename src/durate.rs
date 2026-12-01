//! Le durate dei brani per la griglia della playlist.
//!
//! Si leggono solo per le righe che vanno a vista, in un thread a parte: su un
//! disco di rete aprire migliaia di file bloccherebbe la finestra.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::sync::mpsc::{Receiver, Sender, channel};

use gtk::gio;
use gtk::prelude::*;
use lofty::file::AudioFile;

pub struct Durate {
    note: RefCell<HashMap<String, u64>>,
    chieste: RefCell<HashSet<String>>,
    richieste: Sender<String>,
    risposte: Receiver<(String, u64)>,
}

impl Default for Durate {
    fn default() -> Self {
        let (richieste, da_leggere) = channel::<String>();
        let (rispondi, risposte) = channel();
        std::thread::spawn(move || {
            let mut pila = Vec::new();
            // Per prime le richieste più recenti: sono le righe che stai guardando.
            loop {
                if pila.is_empty() {
                    match da_leggere.recv() {
                        Ok(uri) => pila.push(uri),
                        Err(_) => return,
                    }
                }
                pila.extend(da_leggere.try_iter());
                let Some(uri) = pila.pop() else { continue };
                if let Some(secondi) = leggi(&uri) {
                    if rispondi.send((uri, secondi)).is_err() {
                        return;
                    }
                }
            }
        });
        Durate {
            note: Default::default(),
            chieste: Default::default(),
            richieste,
            risposte,
        }
    }
}

/// La durata di un file locale, dalle sue intestazioni. Le radio non ne hanno.
fn leggi(uri: &str) -> Option<u64> {
    let percorso = gio::File::for_uri(uri).path()?;
    let file = lofty::read_from_path(percorso).ok()?;
    Some(file.properties().duration().as_secs()).filter(|s| *s > 0)
}

impl Durate {
    pub fn nota(&self, uri: &str) -> Option<u64> {
        self.note.borrow().get(uri).copied()
    }

    pub fn imposta(&self, uri: &str, secondi: u64) {
        self.note.borrow_mut().insert(uri.to_string(), secondi);
    }

    /// Mette in lettura la durata di un file, una volta sola.
    pub fn richiedi(&self, uri: &str) {
        if uri.starts_with("file:") && self.nota(uri).is_none() {
            if self.chieste.borrow_mut().insert(uri.to_string()) {
                let _ = self.richieste.send(uri.to_string());
            }
        }
    }

    /// Prende le durate lette nel frattempo; vero se ne è arrivata qualcuna.
    pub fn raccogli(&self) -> bool {
        let mut nuove = false;
        for (uri, secondi) in self.risposte.try_iter() {
            // Quella di GStreamer, se c'è già, vince.
            self.note.borrow_mut().entry(uri).or_insert(secondi);
            nuove = true;
        }
        nuove
    }
}

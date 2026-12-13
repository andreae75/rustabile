//! La coda di riproduzione: le voci e quale sta suonando.

use crate::Voce;

#[derive(Default)]
pub struct Coda {
    pub voci: Vec<Voce>,
    pub corrente: Option<usize>,
}

impl Coda {
    /// "3. Titolo", come compare nel display e nel pannello.
    pub fn testo_riga(&self, i: usize) -> String {
        format!("{}. {}", i + 1, self.voci[i].nome)
    }

    /// Toglie la voce in corso. Restituisce il suo indice, dove ora c'è la successiva.
    pub fn togli_corrente(&mut self) -> Option<usize> {
        let i = self.corrente.take()?;
        self.voci.remove(i);
        Some(i)
    }

    pub fn svuota(&mut self) {
        self.voci.clear();
        self.corrente = None;
    }

    /// La playlist in formato M3U: percorsi completi per i file, indirizzi per le radio.
    /// `durata` dice quanto dura ogni brano, se si sa.
    pub fn m3u(&self, durata: impl Fn(&Voce) -> Option<u64>) -> String {
        let mut testo = String::from("#EXTM3U\n");
        for voce in &self.voci {
            let dove = crate::voci::percorso(&voce.uri)
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_else(|| voce.uri.clone());
            let secondi = durata(voce).map_or(-1, |s| s as i64);
            testo.push_str(&format!("#EXTINF:{secondi},{}\n", voce.nome));
            // Le tracce di un .cue: il pezzo del file, scritto come lo legge anche VLC.
            if let Some(tratto) = voce.tratto {
                testo.push_str(&format!("#EXTVLCOPT:start-time={}\n", tratto.inizio));
                if let Some(fine) = tratto.fine {
                    testo.push_str(&format!("#EXTVLCOPT:stop-time={fine}\n"));
                }
            }
            testo.push_str(&format!("{dove}\n"));
        }
        testo
    }
}

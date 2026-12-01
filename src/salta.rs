//! "Salta al brano", il tasto J di Winamp: scrivi qualche lettera, Invio e parte.

use std::cell::RefCell;
use std::rc::Rc;

use gtk::prelude::*;
use gtk::{gdk, glib};

use rustabile_nucleo::{Testo, t};

use crate::Stato;

/// Le posizioni dei nomi che contengono tutte le parole cercate, in qualunque
/// ordine e senza badare alle maiuscole. Senza parole, tutti.
fn cerca<'a>(nomi: impl Iterator<Item = &'a str>, testo: &str) -> Vec<usize> {
    let parole: Vec<String> = testo.split_whitespace().map(str::to_lowercase).collect();
    nomi.enumerate()
        .filter(|(_, nome)| {
            let nome = nome.to_lowercase();
            parole.iter().all(|p| nome.contains(p))
        })
        .map(|(i, _)| i)
        .collect()
}

/// Apre la finestrella di ricerca sopra il lettore.
pub fn mostra(genitore: &gtk::ApplicationWindow, stato: &Rc<RefCell<Stato>>) {
    if stato.borrow().coda.voci.is_empty() {
        return;
    }

    let campo = gtk::SearchEntry::new();
    // La ricerca segue ogni tasto: Invio deve valere su quello che vedi.
    campo.set_search_delay(0);

    let elenco = gtk::StringList::new(&[]);
    let scelta = gtk::SingleSelection::new(Some(elenco.clone()));
    let fabbrica = gtk::SignalListItemFactory::new();
    fabbrica.connect_setup(|_, oggetto| {
        let riga = oggetto.downcast_ref::<gtk::ListItem>().expect("ListItem");
        let etichetta = gtk::Label::new(None);
        etichetta.set_xalign(0.0);
        etichetta.set_ellipsize(gtk::pango::EllipsizeMode::End);
        riga.set_child(Some(&etichetta));
    });
    fabbrica.connect_bind(|_, oggetto| {
        let riga = oggetto.downcast_ref::<gtk::ListItem>().expect("ListItem");
        if let (Some(testo), Some(etichetta)) = (
            riga.item().and_downcast::<gtk::StringObject>(),
            riga.child().and_downcast::<gtk::Label>(),
        ) {
            etichetta.set_label(&testo.string());
        }
    });
    let vista = gtk::ListView::new(Some(scelta.clone()), Some(fabbrica));
    vista.set_single_click_activate(true);
    vista.add_css_class("salta");

    // Le posizioni in playlist delle righe mostrate.
    let trovati = Rc::new(RefCell::new(Vec::<usize>::new()));
    let filtra = {
        let (stato, trovati, elenco, scelta, vista) = (
            stato.clone(),
            trovati.clone(),
            elenco.clone(),
            scelta.clone(),
            vista.clone(),
        );
        move |testo: &str| {
            let stato = stato.borrow();
            let posizioni = cerca(stato.coda.voci.iter().map(|v| v.nome.as_str()), testo);
            let righe: Vec<String> = posizioni
                .iter()
                .map(|&i| format!("{}. {}", i + 1, stato.coda.voci[i].nome))
                .collect();
            let righe: Vec<&str> = righe.iter().map(String::as_str).collect();
            // Prima le posizioni, poi l'elenco: così sono sempre allineati.
            trovati.replace(posizioni);
            elenco.splice(0, elenco.n_items(), &righe);
            if elenco.n_items() > 0 {
                scelta.set_selected(0);
                vista.scroll_to(0, gtk::ListScrollFlags::NONE, None);
            }
        }
    };
    filtra("");

    let scorrimento = gtk::ScrolledWindow::new();
    scorrimento.set_child(Some(&vista));
    scorrimento.set_hscrollbar_policy(gtk::PolicyType::Never);
    scorrimento.set_vexpand(true);
    scorrimento.set_has_frame(true);

    let colonna = gtk::Box::new(gtk::Orientation::Vertical, 6);
    colonna.set_margin_top(8);
    colonna.set_margin_bottom(8);
    colonna.set_margin_start(8);
    colonna.set_margin_end(8);
    colonna.append(&campo);
    colonna.append(&scorrimento);

    let finestra = gtk::Window::builder()
        .title(t(Testo::SaltaAlBrano))
        .transient_for(genitore)
        .modal(true)
        .default_width(380)
        .default_height(360)
        .child(&colonna)
        .build();

    let suona = {
        let (stato, finestra) = (stato.clone(), finestra.clone());
        move |riga: u32| {
            let Some(indice) = trovati.borrow().get(riga as usize).copied() else {
                return;
            };
            stato.borrow_mut().suona(indice);
            // Porta l'elenco sul brano scelto, anche se era lontano.
            let griglia = stato.borrow().vista.clone();
            griglia.scroll_to(indice as u32, None, gtk::ListScrollFlags::NONE, None);
            finestra.close();
        }
    };

    campo.connect_search_changed(move |c| filtra(&c.text()));
    let (f, s) = (suona.clone(), scelta.clone());
    campo.connect_activate(move |_| f(s.selected()));
    vista.connect_activate(move |_, riga| suona(riga));

    // Frecce su e giù scelgono il risultato restando nel campo; Esc chiude.
    let tasti = gtk::EventControllerKey::new();
    tasti.set_propagation_phase(gtk::PropagationPhase::Capture);
    let w = finestra.clone();
    tasti.connect_key_pressed(move |_, tasto, _, _| {
        let passo: i64 = match tasto {
            gdk::Key::Down => 1,
            gdk::Key::Up => -1,
            gdk::Key::Escape => {
                w.close();
                return glib::Propagation::Stop;
            }
            _ => return glib::Propagation::Proceed,
        };
        let n = scelta.n_items() as i64;
        if n > 0 {
            let nuova = (scelta.selected() as i64 + passo).clamp(0, n - 1) as u32;
            scelta.set_selected(nuova);
            vista.scroll_to(nuova, gtk::ListScrollFlags::NONE, None);
        }
        glib::Propagation::Stop
    });
    finestra.add_controller(tasti);

    finestra.present();
    campo.grab_focus();
}

#[cfg(test)]
mod test {
    use super::cerca;

    #[test]
    fn tutte_le_parole_in_qualunque_ordine() {
        let nomi = [
            "Zero Assoluto - Sei Parte Di Me",
            "2Pac - Changes",
            "Zero - Altro",
        ];
        let c = |t| cerca(nomi.iter().copied(), t);
        assert_eq!(c(""), [0, 1, 2]);
        assert_eq!(c("ZERO"), [0, 2]);
        assert_eq!(c("parte zero"), [0]);
        assert!(c("niente").is_empty());
    }
}

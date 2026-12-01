//! Quale brano viene dopo (e prima), con o senza "casuale" e "ripeti".
//! I brani si riconoscono dal loro numero di serie, che non cambia se li sposti.

use std::collections::HashSet;

/// La memoria del giro casuale: cosa è già suonato e in che ordine.
#[derive(Default)]
pub struct Giro {
    suonati: HashSet<u64>,
    storia: Vec<u64>,
}

impl Giro {
    pub fn segna(&mut self, id: u64) {
        self.suonati.insert(id);
    }

    pub fn ricorda(&mut self, id: u64) {
        self.storia.push(id);
    }

    pub fn ricomincia(&mut self) {
        self.suonati.clear();
        self.storia.clear();
    }

    /// La posizione del brano da suonare dopo; `None` se la playlist è finita.
    /// `caso(n)` sceglie un numero da 0 a n-1.
    pub fn avanti(
        &mut self,
        ids: &[u64],
        corrente: Option<usize>,
        casuale: bool,
        ripeti: bool,
        caso: impl FnOnce(usize) -> usize,
    ) -> Option<usize> {
        if ids.is_empty() {
            return None;
        }
        if !casuale {
            let dopo = corrente.map_or(0, |i| i + 1);
            return if dopo < ids.len() {
                Some(dopo)
            } else {
                ripeti.then_some(0)
            };
        }
        let liberi = |suonati: &HashSet<u64>| -> Vec<usize> {
            (0..ids.len())
                .filter(|&i| Some(i) != corrente && !suonati.contains(&ids[i]))
                .collect()
        };
        let mut scelta = liberi(&self.suonati);
        if scelta.is_empty() {
            if !ripeti {
                return None;
            }
            // Giro finito: se ne comincia un altro.
            self.suonati.clear();
            scelta = liberi(&self.suonati);
            if scelta.is_empty() {
                return corrente; // un brano solo
            }
        }
        scelta.get(caso(scelta.len())).copied()
    }

    /// La posizione del brano di prima.
    pub fn indietro(
        &mut self,
        ids: &[u64],
        corrente: usize,
        casuale: bool,
        ripeti: bool,
    ) -> Option<usize> {
        if casuale {
            // Si ripercorre la strada fatta, saltando i brani tolti nel frattempo.
            while let Some(id) = self.storia.pop() {
                if let Some(i) = ids.iter().position(|&x| x == id) {
                    return Some(i);
                }
            }
            return None;
        }
        match corrente {
            0 => ripeti.then(|| ids.len().saturating_sub(1)),
            i => Some(i - 1),
        }
    }
}

#[cfg(test)]
mod test {
    use super::*;

    #[test]
    fn in_ordine_e_ripeti() {
        let (ids, mut g) = ([10, 20, 30], Giro::default());
        assert_eq!(g.avanti(&ids, Some(0), false, false, |_| 0), Some(1));
        assert_eq!(g.avanti(&ids, Some(2), false, false, |_| 0), None);
        assert_eq!(g.avanti(&ids, Some(2), false, true, |_| 0), Some(0));
        assert_eq!(g.indietro(&ids, 0, false, false), None);
        assert_eq!(g.indietro(&ids, 0, false, true), Some(2));
    }

    #[test]
    fn casuale_senza_ripetizioni() {
        let (ids, mut g) = ([10, 20, 30], Giro::default());
        g.segna(10);
        let b = g.avanti(&ids, Some(0), true, false, |n| n - 1).unwrap();
        assert_eq!(b, 2);
        g.ricorda(10);
        g.segna(30);
        assert_eq!(g.avanti(&ids, Some(2), true, false, |_| 0), Some(1));
        g.segna(20);
        assert_eq!(g.avanti(&ids, Some(1), true, false, |_| 0), None);
        assert_eq!(g.avanti(&ids, Some(1), true, true, |_| 0), Some(0));
        assert_eq!(g.indietro(&ids, 2, true, false), Some(0));
        assert_eq!(g.indietro(&ids, 0, true, false), None);
    }
}

use hbk_book::{Book, Chapter, Metadata};
use serde_json::Value;
use std::collections::{HashSet, VecDeque};
use std::mem;
use uuid::Uuid;

const HISTORY_LIMIT: usize = 100;

struct EmptyBookState {
    metadata: Metadata,
    cover: Option<Vec<u8>>,
    cover_suppressed: bool,
}

impl EmptyBookState {
    fn take(book: &mut Book) -> Self {
        Self {
            metadata: mem::take(&mut book.metadata),
            cover: book.cover.take(),
            cover_suppressed: mem::take(&mut book.cover_suppressed),
        }
    }

    fn restore(self, book: &mut Book) {
        book.metadata = self.metadata;
        book.cover = self.cover;
        book.cover_suppressed = self.cover_suppressed;
    }
}

struct Snapshot {
    chapters: Vec<Chapter>,
    cleared_book: Option<EmptyBookState>,
}

impl Snapshot {
    fn swap(book: &mut Book, chapters: Vec<Chapter>) -> Self {
        let cleared_book = chapters.is_empty().then(|| EmptyBookState::take(book));
        Self {
            chapters: mem::replace(&mut book.chapters, chapters),
            cleared_book,
        }
    }

    fn restore(self, book: &mut Book) -> Self {
        let was_empty = book.chapters.is_empty();
        let other = Self::swap(book, self.chapters);
        if was_empty {
            if let Some(state) = self.cleared_book {
                state.restore(book);
            }
        }
        other
    }
}

#[derive(Default)]
pub struct History {
    undo: VecDeque<Snapshot>,
    redo: Vec<Snapshot>,
}

impl History {
    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn apply(&mut self, book: &mut Book, request: &Value) -> Result<(), String> {
        let action = string(request, "action")?;
        match action {
            "undo" => {
                if let Some(snapshot) = self.undo.pop_back() {
                    self.redo.push(snapshot.restore(book));
                }
            }
            "redo" => {
                if let Some(snapshot) = self.redo.pop() {
                    self.undo.push_back(snapshot.restore(book));
                }
            }
            _ => {
                let mut chapters = book.chapters.clone();
                edit(&mut chapters, action, request)?;
                if chapters == book.chapters {
                    return Ok(());
                }
                // Aufeinanderfolgende Titeleingaben am selben Kapitel bilden
                // wie auf dem Mac einen Rückgängig-Schritt.
                let coalesces = single_title_edit(&book.chapters, &chapters).is_some_and(|id| {
                    self.undo.back().is_some_and(|previous| {
                        single_title_edit(&previous.chapters, &book.chapters) == Some(id)
                    })
                });
                let previous = Snapshot::swap(book, chapters);
                if coalesces {
                    self.redo.clear();
                } else {
                    self.record(previous);
                }
            }
        }
        Ok(())
    }

    /// Hängt einen abgeschlossenen Import als einen Rückgängig-Schritt an.
    pub fn imported(&mut self, book: &mut Book, new_chapters: Vec<Chapter>) {
        if new_chapters.is_empty() {
            return;
        }
        let previous = Snapshot {
            chapters: book.chapters.clone(),
            cleared_book: None,
        };
        book.chapters.extend(new_chapters);
        self.record(previous);
    }

    fn record(&mut self, previous: Snapshot) {
        if self.undo.len() == HISTORY_LIMIT {
            self.undo.pop_front();
        }
        self.undo.push_back(previous);
        self.redo.clear();
    }
}

fn single_title_edit<'a>(before: &'a [Chapter], after: &[Chapter]) -> Option<&'a str> {
    if before.len() != after.len() {
        return None;
    }
    let mut changed = None;
    for (old, new) in before.iter().zip(after).filter(|(old, new)| old != new) {
        if changed.is_some()
            || old.id != new.id
            || old.source_id != new.source_id
            || old.source != new.source
            || old.read_source != new.read_source
            || old.start != new.start
            || old.duration != new.duration
            || old.sha256 != new.sha256
        {
            return None;
        }
        changed = Some(old.id.as_str());
    }
    changed
}

fn string<'a>(request: &'a Value, field: &str) -> Result<&'a str, String> {
    request[field]
        .as_str()
        .ok_or_else(|| format!("Das Feld „{field}“ fehlt oder ist ungültig."))
}

fn ids(request: &Value) -> Result<HashSet<&str>, String> {
    request["ids"]
        .as_array()
        .ok_or("Die Kapitelauswahl fehlt.")?
        .iter()
        .map(|value| value.as_str().ok_or_else(|| "Ungültige Kapitel-ID.".into()))
        .collect()
}

fn single_selection(request: &Value) -> Result<&str, String> {
    let ids = ids(request)?;
    if ids.len() != 1 {
        return Err("Diese Aktion benötigt genau ein ausgewähltes Kapitel.".into());
    }
    Ok(ids.into_iter().next().unwrap())
}

pub fn can_merge(chapters: &[Chapter], index: usize) -> bool {
    let Some(pair) = chapters.get(index..).and_then(|tail| tail.get(..2)) else {
        return false;
    };
    let (first, second) = (&pair[0], &pair[1]);
    first.source == second.source
        && first.read_source == second.read_source
        && (first.sha256.is_empty() || second.sha256.is_empty() || first.sha256 == second.sha256)
        && first.duration > 0.0
        && second.duration > 0.0
        && (first.duration + second.duration).is_finite()
        && (first.start + first.duration - second.start).abs() < 0.001
}

fn edit(chapters: &mut Vec<Chapter>, action: &str, request: &Value) -> Result<(), String> {
    match action {
        "setChapterTitle" => {
            let id = string(request, "id")?;
            let title = string(request, "title")?;
            if let Some(chapter) = chapters.iter_mut().find(|chapter| chapter.id == id) {
                chapter.title = title.into();
            }
        }
        "numberChapters" => {
            let selected = ids(request)?;
            let prefix = string(request, "prefix")?;
            for (offset, chapter) in chapters
                .iter_mut()
                .filter(|chapter| selected.contains(chapter.id.as_str()))
                .enumerate()
            {
                chapter.title = format!("{prefix} {}", offset + 1);
            }
        }
        "deleteChapters" => {
            let selected = ids(request)?;
            chapters.retain(|chapter| !selected.contains(chapter.id.as_str()));
        }
        "moveChapters" => {
            let id = single_selection(request)?;
            let direction = request["direction"]
                .as_i64()
                .filter(|value| matches!(value, -1 | 1))
                .ok_or("Ungültige Verschieberichtung.")?;
            if let Some(index) = chapters.iter().position(|chapter| chapter.id == id) {
                if let Some(target) = index
                    .checked_add_signed(direction as isize)
                    .filter(|target| *target < chapters.len())
                {
                    chapters.swap(index, target);
                }
            }
        }
        "reorderChapters" => {
            let selected = ids(request)?;
            let before = match request.get("beforeId") {
                Some(Value::Null) => None,
                Some(Value::String(id)) => Some(id.as_str()),
                _ => return Err("Ungültiges Ziel für die Kapitelsortierung.".into()),
            };
            if before.is_some_and(|id| selected.contains(id)) {
                return Ok(());
            }
            let (moved, mut remaining): (Vec<_>, Vec<_>) = mem::take(chapters)
                .into_iter()
                .partition(|chapter| selected.contains(chapter.id.as_str()));
            let target = match before {
                Some(id) => remaining
                    .iter()
                    .position(|chapter| chapter.id == id)
                    .ok_or("Das Zielkapitel ist nicht mehr verfügbar.")?,
                None => remaining.len(),
            };
            remaining.splice(target..target, moved);
            *chapters = remaining;
        }
        "splitChapter" => {
            let id = string(request, "id")?;
            let position = request["position"]
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or("Ungültige Abspielposition.")?;
            let Some(index) = chapters.iter().position(|chapter| chapter.id == id) else {
                return Ok(());
            };
            let original = &chapters[index];
            let next_start = original.start + position;
            let remaining = original.duration - position;
            if position <= 0.01
                || remaining <= 0.01
                || !remaining.is_finite()
                || !next_start.is_finite()
            {
                return Err("Die Teilung muss mehr als 0,01 Sekunden von beiden Kapitelenden entfernt liegen.".into());
            }
            let first = Chapter {
                id: Uuid::new_v4().to_string(),
                duration: position,
                ..original.clone()
            };
            let second = Chapter {
                id: Uuid::new_v4().to_string(),
                start: next_start,
                duration: remaining,
                title: format!("{} (2)", original.title),
                ..original.clone()
            };
            chapters.splice(index..=index, [first, second]);
        }
        "mergeChapters" => {
            let id = single_selection(request)?;
            let Some(index) = chapters.iter().position(|chapter| chapter.id == id) else {
                return Ok(());
            };
            if !can_merge(chapters, index) {
                return Err("Das folgende Kapitel ist kein direkt anschließender Abschnitt derselben Quelle.".into());
            }
            let first = &chapters[index];
            let second = &chapters[index + 1];
            // Ein bereits ermittelter Quellfingerabdruck bleibt beim Zusammenführen erhalten.
            let source = if first.sha256.is_empty() && !second.sha256.is_empty() {
                second
            } else {
                first
            };
            let merged = Chapter {
                id: Uuid::new_v4().to_string(),
                start: first.start,
                duration: first.duration + second.duration,
                title: first.title.clone(),
                ..source.clone()
            };
            chapters.splice(index..=index + 1, [merged]);
        }
        _ => return Err(format!("Unbekannte Kapitelaktion „{action}“.")),
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn chapter(id: &str, start: f64, duration: f64) -> Chapter {
        Chapter {
            id: id.into(),
            source_id: "source".into(),
            source: "Original.wav".into(),
            read_source: "Mitgeführt.wav".into(),
            start,
            duration,
            title: id.into(),
            sha256: "fingerprint".into(),
        }
    }

    fn chapter_ids(book: &Book) -> Vec<&str> {
        book.chapters
            .iter()
            .map(|chapter| chapter.id.as_str())
            .collect()
    }

    #[test]
    fn splits_at_relative_position_and_merges_adjacent_source_sections() {
        let original = chapter("a", 19.0, 7.0);
        let mut book = Book {
            chapters: vec![original.clone()],
            ..Book::default()
        };
        let mut history = History::default();

        assert!(history
            .apply(
                &mut book,
                &json!({"action":"splitChapter","id":"a","position":0.01})
            )
            .is_err());
        assert!(!history.can_undo());
        history
            .apply(
                &mut book,
                &json!({"action":"splitChapter","id":"a","position":2.5}),
            )
            .unwrap();
        let (first, second) = (&book.chapters[0], &book.chapters[1]);
        assert_ne!(first.id, original.id);
        assert_ne!(second.id, original.id);
        assert_ne!(first.id, second.id);
        assert_eq!((first.start, first.duration), (19.0, 2.5));
        assert_eq!((second.start, second.duration), (21.5, 4.5));
        assert_eq!(second.title, "a (2)");
        assert_eq!(second.source_id, original.source_id);
        assert_eq!(second.read_source, original.read_source);
        assert_eq!(second.sha256, original.sha256);

        let split = book.chapters.clone();
        let merge_request = json!({"action":"mergeChapters","ids":[first.id]});
        assert!(can_merge(&split, 0));
        let mut incompatible = split.clone();
        incompatible[1].sha256 = "anderer Fingerabdruck".into();
        assert!(!can_merge(&incompatible, 0));
        incompatible[1] = split[1].clone();
        incompatible[1].start += 0.002;
        assert!(!can_merge(&incompatible, 0));
        assert!(!can_merge(&split, usize::MAX));

        history.apply(&mut book, &merge_request).unwrap();
        assert_eq!(book.chapters.len(), 1);
        assert_ne!(book.chapters[0].id, original.id);
        assert_eq!(
            (book.chapters[0].start, book.chapters[0].duration),
            (19.0, 7.0)
        );
        assert_eq!(book.chapters[0].title, original.title);
        history.apply(&mut book, &json!({"action":"undo"})).unwrap();
        assert_eq!(book.chapters, split);
        history.apply(&mut book, &json!({"action":"undo"})).unwrap();
        assert_eq!(book.chapters, [original]);
    }

    #[test]
    fn moves_selection_and_numbers_in_project_order() {
        let mut book = Book {
            chapters: ["a", "b", "c", "d"]
                .map(|id| chapter(id, 0.0, 1.0))
                .to_vec(),
            ..Book::default()
        };
        let mut history = History::default();
        for request in [
            json!({"action":"reorderChapters","ids":["d","b"],"beforeId":"a"}),
            json!({"action":"moveChapters","ids":["b"],"direction":1}),
            json!({"action":"numberChapters","ids":["c","d","b"],"prefix":"Kapitel"}),
        ] {
            history.apply(&mut book, &request).unwrap();
        }
        assert_eq!(chapter_ids(&book), ["d", "b", "a", "c"]);
        let titles: Vec<_> = book
            .chapters
            .iter()
            .map(|chapter| chapter.title.as_str())
            .collect();
        assert_eq!(titles, ["Kapitel 1", "Kapitel 2", "a", "Kapitel 3"]);

        let before = book.chapters.clone();
        assert!(history
            .apply(
                &mut book,
                &json!({"action":"reorderChapters","ids":["d"],"beforeId":"gone"})
            )
            .is_err());
        assert_eq!(book.chapters, before);
        history
            .apply(
                &mut book,
                &json!({"action":"reorderChapters","ids":["d"],"beforeId":null}),
            )
            .unwrap();
        assert_eq!(chapter_ids(&book), ["b", "a", "c", "d"]);
    }

    #[test]
    fn regular_history_does_not_restore_later_metadata_and_coalesces_titles() {
        let mut book = Book {
            chapters: vec![chapter("a", 0.0, 1.0)],
            cover: Some(vec![1]),
            ..Book::default()
        };
        let mut history = History::default();
        for title in ["Ka", "Kapitel"] {
            history
                .apply(
                    &mut book,
                    &json!({"action":"setChapterTitle","id":"a","title":title}),
                )
                .unwrap();
        }
        book.metadata.title = "Neues Hörbuch".into();
        book.cover = Some(vec![2]);
        history.apply(&mut book, &json!({"action":"undo"})).unwrap();
        assert_eq!(book.chapters[0].title, "a");
        assert!(!history.can_undo());
        assert!(history.can_redo());
        assert_eq!(book.metadata.title, "Neues Hörbuch");
        assert_eq!(book.cover.as_deref(), Some([2].as_slice()));

        history
            .apply(
                &mut book,
                &json!({"action":"setChapterTitle","id":"a","title":"a"}),
            )
            .unwrap();
        assert!(history.can_redo());
        history.apply(&mut book, &json!({"action":"redo"})).unwrap();
        assert_eq!(book.chapters[0].title, "Kapitel");
        history.apply(&mut book, &json!({"action":"undo"})).unwrap();
        history
            .apply(
                &mut book,
                &json!({"action":"setChapterTitle","id":"a","title":"Neuer Titel"}),
            )
            .unwrap();
        assert!(!history.can_redo());
    }

    #[test]
    fn deleting_final_chapter_clears_and_restores_book_details() {
        for suppressed in [false, true] {
            let mut book = Book {
                chapters: vec![chapter("a", 0.0, 1.0)],
                cover: (!suppressed).then(|| vec![1, 2]),
                cover_suppressed: suppressed,
                ..Book::default()
            };
            book.metadata.author = "Autor".into();
            book.settings.max_duration_hours = Some(5);
            let mut history = History::default();
            history
                .apply(&mut book, &json!({"action":"deleteChapters","ids":["a"]}))
                .unwrap();
            assert!(book.chapters.is_empty());
            assert_eq!(book.metadata, Metadata::default());
            assert!(book.cover.is_none());
            assert!(!book.cover_suppressed);

            history.apply(&mut book, &json!({"action":"undo"})).unwrap();
            assert_eq!(chapter_ids(&book), ["a"]);
            assert_eq!(book.metadata.author, "Autor");
            assert_eq!(book.cover, (!suppressed).then(|| vec![1, 2]));
            assert_eq!(book.cover_suppressed, suppressed);

            book.metadata.author = "Andere Autorin".into();
            history.apply(&mut book, &json!({"action":"redo"})).unwrap();
            assert!(book.chapters.is_empty());
            assert_eq!(book.metadata, Metadata::default());
            assert_eq!(book.settings.max_duration_hours, Some(5));
            history.apply(&mut book, &json!({"action":"undo"})).unwrap();
            assert_eq!(book.metadata.author, "Andere Autorin");
        }
    }

    #[test]
    fn import_is_one_step_and_undoing_first_import_clears_the_book() {
        let mut book = Book::default();
        let mut history = History::default();
        history.imported(&mut book, vec![chapter("a", 0.0, 1.0)]);
        book.metadata.title = "Importiert".into();
        book.cover = Some(vec![1]);
        history.imported(
            &mut book,
            vec![chapter("b", 0.0, 1.0), chapter("c", 0.0, 1.0)],
        );
        assert_eq!(chapter_ids(&book), ["a", "b", "c"]);
        history.apply(&mut book, &json!({"action":"undo"})).unwrap();
        assert_eq!(chapter_ids(&book), ["a"]);
        assert_eq!(book.metadata.title, "Importiert");
        history.apply(&mut book, &json!({"action":"undo"})).unwrap();
        assert!(book.chapters.is_empty());
        assert_eq!(book.metadata, Metadata::default());
        assert!(book.cover.is_none());
        history.apply(&mut book, &json!({"action":"redo"})).unwrap();
        assert_eq!(chapter_ids(&book), ["a"]);
        assert_eq!(book.metadata.title, "Importiert");
        assert_eq!(book.cover, Some(vec![1]));
    }

    #[test]
    fn retains_the_newest_hundred_steps() {
        let mut book = Book {
            chapters: vec![chapter("a", 0.0, 1.0), chapter("b", 0.0, 1.0)],
            ..Book::default()
        };
        let mut history = History::default();
        for step in 1..=101 {
            history
                .apply(
                    &mut book,
                    &json!({"action":"numberChapters","ids":["a","b"],"prefix":step.to_string()}),
                )
                .unwrap();
        }
        for _ in 0..100 {
            history.apply(&mut book, &json!({"action":"undo"})).unwrap();
        }
        assert!(!history.can_undo());
        assert_eq!(book.chapters[0].title, "1 1");
        assert_eq!(book.chapters[1].title, "1 2");
    }
}

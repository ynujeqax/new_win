use super::*;
use crate::native::{
    archive::{Format, tests::pack},
    shell::{
        bin::Swept,
        transfer::tests::{Job, Place},
        undo::undo,
    },
};
use std::sync::Arc;

/// Windows shows the items of an archive as it does those of a phone.
struct Device(Place, phone::Id, Vec<phone::Node>);

impl Device {
    fn new(name: &str) -> Self {
        let place = Place::new(name);
        let long = vec![7; 3_000_000];
        let all: [(&str, &[u8]); 4] = [
            ("DCIM/Camera/One.jpg", &long),
            ("DCIM/Camera/Two.jpg", b"two"),
            ("DCIM/Camera/Trip/Three.jpg", b"three"),
            ("note.txt", b"note"),
        ];
        pack(&place.at("Phone.zip"), Format::Zip, None, &all);
        let id = phone::Id::of_path(&place.at("Phone.zip"));
        let nodes = phone::read(&id, || true).unwrap().unwrap();
        Self(place, id, nodes)
    }

    fn start(&self, folder: &str) -> Job {
        let from = Path::new(r"Phone\Internal storage");
        let transfer = Transfer::fetch(self.1.clone(), from, self.2.clone(), self.0.at(folder));
        let transfer = transfer.recorded(Some(self.0.at("records")));
        Job::run(Arc::new(transfer))
    }
}

#[test]
fn folders_come_from_a_phone_whole_and_with_their_dates() {
    let device = Device::new("phone");
    let _swept = Swept::new(&device.0.0);
    let job = device.start("to/new");
    assert_eq!(job.transfer.sources.len(), 2);
    let (result, done, status) = job.end();
    assert_eq!(result, Outcome::Done);
    assert_eq!((status.files, status.count), (4, 4));
    assert_eq!((status.bytes, status.total), (3_000_012, 3_000_012));
    let place = &device.0;
    let one = place.at("to/new/DCIM/Camera/One.jpg");
    let data = one.metadata().unwrap();
    assert_eq!(data.len(), 3_000_000);
    let shown = device.2.iter().find(|n| n.name == "note.txt").unwrap();
    let note = place.at("to/new/note.txt").metadata().unwrap();
    assert_eq!(note.modified().ok(), shown.modified);
    assert_eq!(place.text("to/new/DCIM/Camera/Trip/Three.jpg"), "three");
    assert_eq!(place.partial(), 0);
    assert_eq!(fs::read_dir(place.at("records")).unwrap().count(), 0);
    // Undo takes back the folder that was made for them.
    undo(&done).0.unwrap();
    assert!(!place.at("to/new").exists() && place.at("Phone.zip").exists());
}

#[test]
fn a_phone_that_goes_away_is_waited_for_and_never_leaves_half_a_file() {
    let device = Device::new("phone-gone");
    let place = &device.0;
    fs::create_dir_all(place.at("to/DCIM/Camera")).unwrap();
    fs::write(place.at("to/DCIM/Camera/One.jpg"), "mine").unwrap();
    let job = device.start("to");
    let answer = |choice| Answer::Conflict { choice, all: true };
    let status = job.until(|p| matches!(p, Phase::Asking(c) if c.clash == Clash::Folders));
    job.transfer
        .answer(status.question, answer(Choice::Replace));
    let status = job.until(|p| matches!(p, Phase::Asking(c) if c.clash == Clash::Files));
    let Phase::Asking(conflict) = &status.phase else {
        panic!()
    };
    assert_eq!(conflict.incoming.size, 3_000_000);
    assert!(conflict.incoming.modified.is_some() && conflict.existing.size == 4);
    // The cable comes out while the question is on the screen.
    fs::rename(place.at("Phone.zip"), place.at("Away.zip")).unwrap();
    job.transfer.answer(status.question, answer(Choice::Both));
    let gone = |p: &Phase| *p == Phase::Blocked(Obstacle::SourceGone);
    let status = job.until(gone);
    assert_eq!((place.partial(), status.failed.len()), (0, 0));
    job.transfer.answer(status.question, Answer::Retry);
    let status = job.until(gone);
    fs::rename(place.at("Away.zip"), place.at("Phone.zip")).unwrap();
    job.transfer.answer(status.question, Answer::Retry);
    let (result, ..) = job.end();
    assert_eq!(result, Outcome::Done);
    assert_eq!(place.text("to/DCIM/Camera/One.jpg"), "mine");
    let both = place.at("to/DCIM/Camera/One (2).jpg");
    assert_eq!(both.metadata().unwrap().len(), 3_000_000);
    assert_eq!(place.partial(), 0);
}

#[test]
fn names_that_windows_cannot_have_stay_on_the_phone() {
    let mut device = Device::new("phone-names");
    let file = device.2.iter().find(|n| !n.folder).unwrap().clone();
    let named = |name: &str| phone::Node {
        name: name.into(),
        ..file.clone()
    };
    device.2 = [r"..\out.txt", "a:b", "CON", "12:30.jpg", "", "fine.txt"]
        .map(named)
        .into();
    let (result, _, status) = device.start("to").end();
    assert_eq!(result, Outcome::Partial);
    assert_eq!((status.files, status.failed.len()), (1, 5));
    assert!(status.failed.iter().all(|(_, p)| *p == Problem::Name));
    assert_eq!(fs::read_dir(device.0.at("to")).unwrap().count(), 1);
    assert!(!device.0.at("out.txt").exists());
}

#[test]
fn unfinished_files_of_a_phone_are_found_after_a_restart() {
    let device = Device::new("phone-record");
    let place = &device.0;
    let transfer = Transfer::fetch(
        device.1.clone(),
        Path::new("Phone"),
        device.2.clone(),
        place.at("to"),
    );
    let transfer = transfer.recorded(Some(place.at("records")));
    let mut plan = transfer.plan.lock().unwrap();
    plan.place = Some(Mark::read(&plan.folder).unwrap());
    transfer.save(&mut plan);
    let half = place.at(&format!("to/~{:x}-3.partial", transfer.id));
    fs::write(&half, "half").unwrap();
    // The program ends here.
    plan.record = None;
    drop(plan);
    let found = interrupted(&place.at("records"));
    let [found] = &found[..] else { panic!() };
    assert_eq!((found.task, found.sources.len()), (Task::Phone, 2));
    found.discard().unwrap();
    assert!(!half.exists());
    assert_eq!(fs::read_dir(place.at("records")).unwrap().count(), 0);
}

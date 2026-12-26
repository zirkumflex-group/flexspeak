//! Who the people on a server Flexspeak knows are, by their roles (`lyl`), and the pictures of
//! those that have one. The pictures are the server's own: each is fetched once, when somebody
//! with that role is first seen, and kept in a folder under its number, which is its checksum.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};

use crate::client::{Member, Snapshot};
use crate::lyl::{self, Role, Roles, Standing};

/// The longest side a picture is kept at: a row's 16 points at three times the size.
const SIZE: u32 = 48;

/// The roles of the people on one server. Empty on a server Flexspeak doesn't know.
#[derive(Debug, Default)]
pub struct RoleIcons {
    /// By client number, for those with a role to show.
    people: HashMap<u16, Vec<Role>>,
    /// What your own roles say of you.
    pub standing: Standing,
    pictures: HashMap<u32, rune::Pixels>,
    /// The pictures asked for on this connection.
    asked: HashSet<u32>,
}

impl RoleIcons {
    /// Reads everyone's roles anew where the server's ranks are `shown`, and puts the people in
    /// each channel in their order. Returns the pictures to get, those of your channel first.
    pub fn read(&mut self, state: &mut Snapshot, shown: bool) -> Vec<u32> {
        if !shown {
            *self = Self::default();
            return Vec::new();
        }
        let roles = Roles::read(state);
        roles.sort(state);
        let everyone = || state.channels.iter().flat_map(|channel| &channel.members);
        self.people = everyone()
            .map(|member| (member.id, roles.of(member)))
            .filter(|(_, held)| !held.is_empty())
            .collect();
        self.standing = everyone()
            .find(|member| member.is_self)
            .map(|me| roles.standing(me))
            .unwrap_or_default();
        let mut due = Vec::new();
        for member in state.current_members().iter().chain(everyone()) {
            for role in self.shown(member) {
                if role.icon != 0
                    && !self.pictures.contains_key(&role.icon)
                    && !self.asked.contains(&role.icon)
                {
                    due.push(role.icon);
                }
            }
            self.asked.extend(&due);
        }
        due
    }

    /// Asks again for what hasn't come, on a new connection.
    pub fn reconnected(&mut self) {
        self.asked.clear();
    }

    pub fn arrived(&mut self, icon: u32, picture: rune::Pixels) {
        self.pictures.insert(icon, picture);
    }

    /// Every role that says who this person is, the most telling first.
    pub fn of(&self, member: &Member) -> &[Role] {
        self.people.get(&member.id).map_or(&[], Vec::as_slice)
    }

    /// Those with a place on the person's row. Names take more of it than pictures.
    fn shown(&self, member: &Member) -> impl Iterator<Item = &Role> {
        let mut named = 0;
        let fits = move |role: &&Role| {
            named += usize::from(role.icon == 0);
            role.icon != 0 || named <= lyl::NAMED
        };
        self.of(member).iter().filter(fits).take(lyl::SHOWN)
    }

    /// Those with a picture that is here, too, and those shown by their name, which have none.
    pub fn drawn(&self, member: &Member) -> impl Iterator<Item = (&Role, Option<&rune::Pixels>)> {
        self.shown(member).filter_map(|role| match role.icon {
            0 => Some((role, None)),
            icon => Some((role, Some(self.pictures.get(&icon)?))),
        })
    }
}

/// Where the pictures of a server's roles are kept: beside the settings file at `settings`.
pub fn folder(settings: &Path, uid: &str) -> PathBuf {
    settings
        .with_file_name("role-icons")
        .join(crate::server_layout::folder_name(uid))
}

/// Reads the pictures kept before. Returns those that aren't here as well. For a worker thread.
pub fn load(folder: &Path, icons: Vec<u32>) -> (Vec<(u32, rune::Pixels)>, Vec<u32>) {
    let mut missing = Vec::new();
    let here = icons
        .into_iter()
        .filter_map(|icon| {
            let picture = std::fs::read(folder.join(icon.to_string()))
                .ok()
                .and_then(|bytes| pixels(&bytes));
            if picture.is_none() {
                missing.push(icon);
            }
            Some((icon, picture?))
        })
        .collect();
    (here, missing)
}

/// Reads a picture the server sent and keeps it. For a worker thread.
pub fn keep(folder: Option<&Path>, icon: u32, bytes: &[u8]) -> Option<rune::Pixels> {
    let picture = pixels(bytes)?;
    if let Some(folder) = folder {
        let kept = std::fs::create_dir_all(folder)
            .and_then(|()| std::fs::write(folder.join(icon.to_string()), bytes));
        if let Err(error) = kept {
            tracing::warn!(target: "flexspeak::connection", icon, %error, "role icon not kept");
        }
    }
    Some(picture)
}

/// The icons are drawn pixel by pixel, mostly 16 on a side. Those are made larger by whole
/// steps, so they stay crisp on a screen that scales them.
fn pixels(bytes: &[u8]) -> Option<rune::Pixels> {
    let (picture, _) = crate::chat_preview::decode(bytes, SIZE)?;
    let image = image::RgbaImage::from_raw(picture.width, picture.height, picture.rgba)?;
    let times = SIZE / image.width().max(image.height()).max(1);
    let image = if times > 1 {
        let (width, height) = (image.width() * times, image.height() * times);
        image::imageops::resize(&image, width, height, image::imageops::FilterType::Nearest)
    } else {
        image
    };
    Some(rune::Pixels::from_rgba(
        image.width(),
        image.height(),
        image.into_raw(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::scenes::lyl::state;

    const ADMIN: u32 = 718367874;
    const OFFICER: u32 = 1716038897;
    const TAXI: u32 = 2370370708;

    fn picture() -> rune::Pixels {
        rune::Pixels::from_rgba(1, 1, vec![0; 4])
    }

    #[test]
    fn a_picture_is_asked_for_once_and_those_beside_you_first() {
        let people: &[(u64, &'static str, &'static [u64], u64)] = &[
            (868, "Kofi", &[280], 0),
            (899, "Jan", &[], 0),
            (899, "Ida", &[261, 208], 0),
        ];
        let mut state = state(people);
        let mut icons = RoleIcons::default();
        assert_eq!(icons.read(&mut state, true), [ADMIN, OFFICER, TAXI]);
        let again = icons.read(&mut state, true);
        assert!(again.is_empty(), "they are on their way");
        icons.arrived(ADMIN, picture());
        let ida = &state.current_members()[0].clone();
        assert_eq!(ida.name, "Ida");
        assert_eq!(icons.of(ida).len(), 2);
        let drawn: Vec<_> = icons.drawn(ida).map(|(role, _)| role.icon).collect();
        assert_eq!(drawn, [ADMIN], "the other has no picture yet");
        // What didn't come is asked for again on the next connection.
        icons.reconnected();
        assert_eq!(icons.read(&mut state, true), [OFFICER, TAXI]);
        // Any other server has none of this.
        assert!(icons.read(&mut state, false).is_empty());
        assert!(icons.of(ida).is_empty());
    }

    /// A rank and two units: the server has no picture of a unit, so none is asked for.
    #[test]
    fn a_role_without_a_picture_is_drawn_at_once_by_its_name() {
        let people: &[(u64, &'static str, &'static [u64], u64)] = &[
            (899, "Jan", &[], 0),
            (899, "Ole", &[261, 395, 480, 242], 183),
        ];
        let mut state = state(people);
        let mut icons = RoleIcons::default();
        assert_eq!(icons.read(&mut state, true), [OFFICER]);
        let ole = &state.current_members()[0];
        assert_eq!(ole.name, "Ole");
        let names = |icons: &RoleIcons| -> Vec<_> {
            let drawn = icons.drawn(ole);
            drawn.map(|(role, _)| role.name.clone()).collect()
        };
        assert_eq!(names(&icons), ["LS", "BKA"], "two at most");
        icons.arrived(OFFICER, picture());
        assert_eq!(names(&icons), ["Polizeikommissar", "LS", "BKA"]);
        // The tooltip has all of them.
        assert_eq!(icons.of(ole).len(), 5);
    }

    #[test]
    fn a_picture_is_kept_once_it_is_one() {
        let folder =
            std::env::temp_dir().join(format!("flexspeak-role-icons-{}", std::process::id()));
        let mut file = std::io::Cursor::new(Vec::new());
        image::RgbaImage::from_pixel(16, 16, image::Rgba([200, 30, 30, 255]))
            .write_to(&mut file, image::ImageFormat::Png)
            .unwrap();
        assert!(keep(Some(&folder), 2000, b"not a picture").is_none());
        assert!(!folder.exists());
        let kept = keep(Some(&folder), 2001, file.get_ref()).expect("a picture");
        let size = kept.with_rgba(|width, height, _| (width, height));
        assert_eq!(size, Some((48, 48)), "in whole steps");
        let (here, missing) = load(&folder, vec![2000, 2001]);
        assert_eq!(here.len(), 1);
        assert_eq!(here[0].0, 2001);
        assert_eq!(missing, [2000]);
        std::fs::remove_dir_all(&folder).unwrap();
    }
}

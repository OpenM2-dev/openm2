//! Our guild in `openm2 play` (`docs/specs/ui.md`, "The guild";
//! `docs/specs/protocol/openm2/guilds.md`): G opens its window, on four
//! tabs as in the client's: what it is, its board, its members, its ranks.
//!
//! - An NPC that lets us found one asks for its name; why it didn't work
//!   shows there.
//! - A player that invites us gets the question, Yes or No, and so does
//!   what can't be taken back: leaving, disbanding, removing a member,
//!   handing the guild on.
//! - Its mark is picked from the pictures in the player's folder of marks
//!   (`marks.rs`).
//! - What else happens to it is a line in the chat ([`guild_line`]).

use std::collections::BTreeMap;
use std::sync::Arc;

use m2_core::{
    Command, Event, GUILD_LEADER, GUILD_POST, Guild, GuildAsk, GuildChange, GuildEnd, GuildMember,
    GuildNotice, GuildRank, GuildRights, KnownGuild, World,
};
use m2_ui::{Colour, Length, Ui};

use crate::interface::{ids, printable};
use crate::inventory::grouped;
use crate::marks::{MarkFolder, MarkPictures};
use crate::messenger::FriendAction;
use crate::screens::job_name;

/// The rows of a page of members.
const ROWS: usize = ids::GUILD_MEMBERS.len();
/// The pictures on a page of them.
const FILES: usize = ids::GUILD_MARKS_FILES.len();
/// The letters of a message a row has room for, as the client has it; the
/// rest shows under the pointer.
const TEXT_LETTERS: usize = 35;
/// The letters of a file's name a button has room for.
const FILE_LETTERS: usize = 26;
/// The letters of a folder's path the window has room for.
const PATH_LETTERS: usize = 50;

/// The pictures of our guild's mark and of the one picked, as the layout
/// names them.
const MARK: &str = "@guild_mark";
const PREVIEW: &str = "@guild_preview";

const DETAIL_COLOUR: Colour = [220, 220, 220, 255];

/// The window's tabs.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tab {
    Info,
    Board,
    Members,
    Ranks,
}

impl Tab {
    const ALL: [(Tab, &'static str, &'static str); 4] = [
        (Tab::Info, ids::GUILD_TAB_INFO, ids::GUILD_INFO),
        (Tab::Board, ids::GUILD_TAB_BOARD, ids::GUILD_BOARD),
        (Tab::Members, ids::GUILD_TAB_LIST, ids::GUILD_LIST),
        (Tab::Ranks, ids::GUILD_TAB_RANKS, ids::GUILD_RANKS),
    ];
}

/// What the question asks about.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Question {
    /// A player invites us.
    Join(GuildAsk),
    /// Leaving our guild.
    Leave,
    /// Ending it.
    Disband,
    /// Removing a member.
    Remove(u16),
    /// Making a member its leader.
    HandOn(u16),
}

/// A guild an NPC lets us found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Offer {
    vid: u32,
    level: u8,
    gold: u32,
}

/// The leader's changes to ranks. One goes out at a time, and the next once
/// the rank is as the last one made it: a change sets a rank's name and
/// rights together, so each must begin from what the others made of it.
#[derive(Debug, Default)]
struct RankEdits {
    /// The rank changed by the one under way, and what it is to be.
    sent: Option<(u8, GuildRank)>,
    /// What others are to be, by their numbers.
    wanted: BTreeMap<u8, GuildRank>,
}

impl RankEdits {
    /// What rank `number` of `guild` is once all changes are made.
    fn to_be(&self, guild: &Guild, number: u8) -> Option<GuildRank> {
        let sent = self.sent.iter().find(|(rank, _)| *rank == number);
        self.wanted
            .get(&number)
            .or(sent.map(|(_, rank)| rank))
            .or(guild.rank(number))
            .cloned()
    }

    /// The change to send now, if it is time for one.
    fn next(&mut self, guild: &Guild) -> Option<Command> {
        if let Some((number, rank)) = &self.sent {
            if guild.rank(*number) != Some(rank) {
                return None;
            }
            self.sent = None;
        }
        while let Some((rank, to)) = self.wanted.pop_first() {
            if guild.rank(rank) != Some(&to) {
                self.sent = Some((rank, to.clone()));
                let GuildRank { name, rights } = to;
                return Some(Command::SetGuildRank { rank, name, rights });
            }
        }
        None
    }
}

/// The pictures to pick a mark from, while the window with them is open.
#[derive(Debug, Default)]
struct Files {
    names: Vec<String>,
    page: usize,
    /// The one picked, by its place, and its mark when it could be read.
    picked: Option<(usize, Option<Arc<[u8]>>)>,
}

/// The guild's windows between frames.
pub(crate) struct GuildWindow {
    guild: Option<Guild>,
    /// Its name.
    name: String,
    tab: Tab,
    /// The page of members shown, from 0, and the members of its rows.
    page: usize,
    rows: Vec<u16>,
    /// The member picked.
    picked: Option<u16>,
    /// The member whose rank was clicked: the ranks to give it show.
    giving: Option<u16>,
    /// The rank being renamed.
    renaming: Option<u8>,
    edits: RankEdits,
    /// The messages of the board's rows.
    posts: Vec<u32>,
    question: Option<Question>,
    offer: Option<Offer>,
    folder: MarkFolder,
    files: Files,
}

impl GuildWindow {
    pub fn new() -> Self {
        Self {
            guild: None,
            name: String::new(),
            tab: Tab::Info,
            page: 0,
            rows: Vec::new(),
            picked: None,
            giving: None,
            renaming: None,
            edits: RankEdits::default(),
            posts: Vec::new(),
            question: None,
            offer: None,
            folder: MarkFolder::default(),
            files: Files::default(),
        }
    }

    /// Where the player's pictures for marks are.
    pub fn set_folder(&mut self, folder: MarkFolder) {
        self.folder = folder;
    }

    /// Forgets the game (on leaving it).
    pub fn reset(&mut self, ui: &mut Ui) {
        let folder = std::mem::take(&mut self.folder);
        *self = Self {
            folder,
            ..Self::new()
        };
        for window in [
            ids::GUILD,
            ids::GUILD_NAME_WINDOW,
            ids::GUILD_QUESTION,
            ids::GUILD_MARKS,
        ] {
            ui.set_visible(window, false);
        }
        ui.set_text(ids::GUILD_WRITE, "");
    }

    /// G, and the friends list's button: opens the window, or closes it. A
    /// line to say when we are in no guild.
    pub fn toggle(&mut self, ui: &mut Ui) -> Option<&'static str> {
        if ui.is_visible(ids::GUILD) {
            self.close(ui);
            return None;
        }
        if self.guild.is_none() {
            return Some("You are in no guild.");
        }
        self.show_tab(ui, self.tab);
        ui.set_visible(ids::GUILD, true);
        ui.raise(ids::GUILD);
        None
    }

    fn close(&mut self, ui: &mut Ui) {
        self.giving = None;
        self.stop_renaming(ui);
        ui.set_visible(ids::GUILD, false);
        ui.set_visible(ids::GUILD_MARKS, false);
        if ui.focused() == Some(ids::GUILD_WRITE) {
            ui.blur();
        }
    }

    fn show_tab(&mut self, ui: &mut Ui, tab: Tab) {
        self.tab = tab;
        self.giving = None;
        self.stop_renaming(ui);
        for (each, button, page) in Tab::ALL {
            ui.set_latched(button, each == tab);
            ui.set_visible(page, each == tab);
        }
    }

    fn stop_renaming(&mut self, ui: &mut Ui) {
        if self.renaming.take().is_some() && ui.focused() == Some(ids::GUILD_RENAME_NAME) {
            ui.blur();
        }
        ui.set_visible(ids::GUILD_RENAME, false);
    }

    /// Escape on the question or the guild's name: No, and none. What to
    /// send, if anything; `None` when neither was shown.
    pub fn cancel_question(&mut self, ui: &mut Ui) -> Option<Option<Command>> {
        if self.question.is_some() {
            return Some(self.answer(ui, false));
        }
        self.offer?;
        self.end_offer(ui);
        Some(None)
    }

    /// Escape on the rest, the topmost first. True if any was open.
    pub fn cancel(&mut self, ui: &mut Ui) -> bool {
        if ui.is_visible(ids::GUILD_MARKS) {
            ui.set_visible(ids::GUILD_MARKS, false);
            return true;
        }
        if self.giving.take().is_some() {
            return true;
        }
        if self.renaming.is_some() {
            self.stop_renaming(ui);
            return true;
        }
        let open = ui.is_visible(ids::GUILD);
        self.close(ui);
        open
    }

    fn end_offer(&mut self, ui: &mut Ui) {
        self.offer = None;
        if ui.focused() == Some(ids::GUILD_NAME_VALUE) {
            ui.blur();
        }
        ui.set_visible(ids::GUILD_NAME_WINDOW, false);
    }

    fn ask(&mut self, ui: &mut Ui, question: Question) {
        let (text, more) = self.words(&question);
        ui.set_text(ids::GUILD_QUESTION_TEXT, &text);
        ui.set_text(ids::GUILD_QUESTION_MORE, more);
        // What is held down was for the one before.
        ui.unpress(ids::GUILD_QUESTION_YES);
        ui.unpress(ids::GUILD_QUESTION_NO);
        ui.put_home(ids::GUILD_QUESTION);
        ui.set_visible(ids::GUILD_QUESTION, true);
        ui.raise(ids::GUILD_QUESTION);
        self.question = Some(question);
    }

    fn words(&self, question: &Question) -> (String, &'static str) {
        let guild = printable(&self.name);
        let name = |member: &u16| {
            let member = self.member(*member);
            member
                .map(|member| printable(&member.name))
                .unwrap_or_default()
        };
        match question {
            Question::Join(GuildAsk { name, guild }) => (
                format!(
                    "{} invites you to the guild {}.",
                    printable(name),
                    printable(guild)
                ),
                "Do you join it?",
            ),
            Question::Leave => (format!("Leave {guild}?"), ""),
            Question::Disband => (
                format!("Disband {guild}?"),
                "It ends for all its members, and nothing brings it back.",
            ),
            Question::Remove(member) => (format!("Remove {} from {guild}?", name(member)), ""),
            Question::HandOn(member) => (
                format!("Make {} the leader of {guild}?", name(member)),
                "You get the lowest rank.",
            ),
        }
    }

    fn answer(&mut self, ui: &mut Ui, yes: bool) -> Option<Command> {
        ui.set_visible(ids::GUILD_QUESTION, false);
        let command = match self.question.take()? {
            Question::Join(GuildAsk { name, .. }) => {
                return Some(Command::AnswerGuild { name, accept: yes });
            }
            Question::Leave => Command::LeaveGuild,
            Question::Disband => Command::DisbandGuild,
            Question::Remove(member) => Command::RemoveFromGuild { member },
            Question::HandOn(member) => Command::SetMemberRank {
                member,
                rank: GUILD_LEADER,
            },
        };
        yes.then_some(command)
    }

    fn member(&self, number: u16) -> Option<&GuildMember> {
        self.guild.as_ref()?.members.get(&number)
    }

    /// Who is there to give another rank: the leader gives them, to anyone
    /// but itself.
    fn may_rank(&self, number: u16) -> bool {
        let guild = self.guild.as_ref();
        guild.is_some_and(|guild| guild.leads() && guild.you != number)
    }

    /// A click in the guild's windows: what it asks for; `None` if it was
    /// not one of theirs.
    pub fn clicked(&mut self, ui: &mut Ui, id: &str) -> Option<Vec<FriendAction>> {
        let command = |command| vec![FriendAction::Command(command)];
        let row = |buttons: &[&str]| buttons.iter().position(|button| *button == id);
        if let Some((tab, _, _)) = Tab::ALL.into_iter().find(|(_, button, _)| *button == id) {
            self.show_tab(ui, tab);
            return Some(Vec::new());
        }
        if let Some(row) = row(&ids::GUILD_PICKS) {
            self.picked = self.rows.get(row).copied();
            self.giving = None;
            return Some(Vec::new());
        }
        if let Some(row) = row(&ids::GUILD_RERANKS) {
            let member = self.rows.get(row).copied();
            let member = member.filter(|member| self.may_rank(*member));
            self.giving = member.filter(|member| self.giving != Some(*member));
            return Some(Vec::new());
        }
        if let Some(place) = row(&ids::GUILD_GIVES) {
            return Some(self.give(ui, place as u8 + 1).map_or(Vec::new(), command));
        }
        if let Some(place) = row(&ids::GUILD_UNPOSTS) {
            let post = self.posts.get(place).copied();
            let remove = post.map(|post| Command::RemoveGuildPost { post });
            return Some(remove.map_or(Vec::new(), command));
        }
        if let Some(place) = row(&ids::GUILD_RENAMES) {
            self.rename(ui, place);
            return Some(Vec::new());
        }
        let checks = [
            (
                &ids::GUILD_INVITES,
                right_to_invite as fn(&mut _) -> &mut bool,
            ),
            (&ids::GUILD_REMOVES, right_to_remove),
            (&ids::GUILD_ANNOUNCES, right_to_announce),
        ];
        for (buttons, right) in checks {
            if let Some(place) = row(buttons) {
                let set = self.change_right(place as u8 + 1, right);
                return Some(set.map_or(Vec::new(), command));
            }
        }
        if let Some(place) = row(&ids::GUILD_MARKS_FILES) {
            self.pick_file(ui, place);
            return Some(Vec::new());
        }
        match id {
            ids::MESSENGER_GUILD => return None,
            ids::GUILD_CLOSE => self.close(ui),
            ids::GUILD_LEAVE => self.ask(ui, Question::Leave),
            ids::GUILD_DISBAND => self.ask(ui, Question::Disband),
            ids::GUILD_PREV => self.page = self.page.saturating_sub(1),
            ids::GUILD_NEXT => self.page += 1,
            ids::GUILD_WHISPER => {
                let member = self.picked.and_then(|number| self.member(number));
                let name = member.map(|member| member.name.clone());
                return Some(name.map(FriendAction::Whisper).into_iter().collect());
            }
            ids::GUILD_REMOVE => {
                if let Some(member) = self.picked {
                    self.ask(ui, Question::Remove(member));
                }
            }
            ids::GUILD_POST_BUTTON => {
                return Some(self.write(ui).map_or(Vec::new(), command));
            }
            ids::GUILD_QUESTION_YES | ids::GUILD_QUESTION_NO => {
                let answer = self.answer(ui, id == ids::GUILD_QUESTION_YES);
                return Some(answer.map_or(Vec::new(), command));
            }
            ids::GUILD_NAME_OK => return Some(self.found(ui).map_or(Vec::new(), command)),
            ids::GUILD_NAME_CANCEL => self.end_offer(ui),
            ids::GUILD_CHOOSE_MARK => self.open_marks(ui),
            ids::GUILD_DROP_MARK => {
                return Some(command(Command::SetGuildMark { mark: Vec::new() }));
            }
            ids::GUILD_MARKS_PREV => self.files.page = self.files.page.saturating_sub(1),
            ids::GUILD_MARKS_NEXT => self.files.page += 1,
            ids::GUILD_MARKS_CLOSE | ids::GUILD_MARKS_CANCEL => {
                ui.set_visible(ids::GUILD_MARKS, false);
            }
            ids::GUILD_MARKS_OK => {
                let Some((_, Some(mark))) = &self.files.picked else {
                    return Some(Vec::new());
                };
                let mark = mark.to_vec();
                ui.set_visible(ids::GUILD_MARKS, false);
                return Some(command(Command::SetGuildMark { mark }));
            }
            _ => return None,
        }
        Some(Vec::new())
    }

    /// Enter in one of the guild's fields, with the command to send; `None`
    /// if it was not one of theirs.
    pub fn submitted(&mut self, ui: &mut Ui, id: &str) -> Option<Option<Command>> {
        Some(match id {
            ids::GUILD_WRITE => self.write(ui),
            ids::GUILD_NAME_VALUE => self.found(ui),
            ids::GUILD_RENAME_NAME => {
                let name = field(ui, ids::GUILD_RENAME_NAME);
                let rank = self.renaming;
                self.stop_renaming(ui);
                let rank = rank.filter(|_| !name.is_empty());
                rank.and_then(|rank| self.edit_rank(rank, |to| to.name = name))
            }
            _ => return None,
        })
    }

    /// Escape in one of them, which has lost the focus.
    pub fn cancelled(&mut self, ui: &mut Ui, id: &str) {
        match id {
            ids::GUILD_RENAME_NAME => self.stop_renaming(ui),
            ids::GUILD_NAME_VALUE => self.end_offer(ui),
            _ => {}
        }
    }

    /// The message written goes onto the board: an announcement after a `!`,
    /// as in the client.
    fn write(&mut self, ui: &mut Ui) -> Option<Command> {
        let text = field(ui, ids::GUILD_WRITE);
        ui.set_text(ids::GUILD_WRITE, "");
        let (announcement, text) = match text.strip_prefix('!') {
            Some(text) => (true, text.trim_start()),
            None => (false, text.as_str()),
        };
        let text: String = text.chars().take(GUILD_POST).collect();
        (!text.is_empty()).then_some(Command::PostToGuild { text, announcement })
    }

    /// The name typed: the guild is to be founded. The window stays until
    /// it is.
    fn found(&mut self, ui: &mut Ui) -> Option<Command> {
        let name = field(ui, ids::GUILD_NAME_VALUE);
        ui.set_text(ids::GUILD_NAME_STATUS, "");
        let Offer { vid, .. } = self.offer?;
        (!name.is_empty()).then_some(Command::FoundGuild { vid, name })
    }

    /// The member whose rank was clicked gets rank `rank`: the leader's
    /// after a question.
    fn give(&mut self, ui: &mut Ui, rank: u8) -> Option<Command> {
        let member = self.giving.take().filter(|member| self.may_rank(*member))?;
        if rank == GUILD_LEADER {
            self.ask(ui, Question::HandOn(member));
            return None;
        }
        let changes = self.member(member)?.rank != rank;
        changes.then_some(Command::SetMemberRank { member, rank })
    }

    /// Opens the field for a new name over the rank at `place`.
    fn rename(&mut self, ui: &mut Ui, place: usize) {
        let Some(guild) = self.guild.as_ref().filter(|guild| guild.leads()) else {
            return;
        };
        let Some(rank) = guild.ranks.get(place) else {
            return;
        };
        ui.set_text(ids::GUILD_RENAME_NAME, &printable(&rank.name));
        if let Some((pos, _)) = place_of(ui, ids::GUILD_RANKS, button(&ids::GUILD_RENAMES, place)) {
            ui.set_pos(ids::GUILD_RENAME, pos);
        }
        ui.set_visible(ids::GUILD_RENAME, true);
        ui.focus(ids::GUILD_RENAME_NAME);
        ui.choose_text(ids::GUILD_RENAME_NAME);
        self.renaming = Some(place as u8 + 1);
    }

    /// The leader changes rank `number`: what to send, if that is at once.
    fn edit_rank(&mut self, number: u8, edit: impl FnOnce(&mut GuildRank)) -> Option<Command> {
        let guild = self.guild.as_ref().filter(|guild| guild.leads())?;
        let mut rank = self.edits.to_be(guild, number)?;
        edit(&mut rank);
        self.edits.wanted.insert(number, rank);
        self.edits.next(guild)
    }

    /// Turns a right of rank `rank` over.
    fn change_right(
        &mut self,
        rank: u8,
        right: fn(&mut GuildRights) -> &mut bool,
    ) -> Option<Command> {
        if rank == GUILD_LEADER {
            return None;
        }
        self.edit_rank(rank, |to| {
            let it = right(&mut to.rights);
            *it = !*it;
        })
    }

    // The mark.

    /// Opens the window with the pictures in the player's folder.
    fn open_marks(&mut self, ui: &mut Ui) {
        self.files = Files::default();
        let (names, why) = match self.folder.list() {
            Ok(names) => (names, String::new()),
            Err(error) => {
                say!("note: marks: {error:#}");
                (Vec::new(), "It can't be read".to_owned())
            }
        };
        self.files.names = names;
        let folder = self.path();
        ui.set_visible(ids::GUILD_MARKS_KINDS, folder.is_some());
        let none = || "There is no folder to take pictures from here.".to_owned();
        let folder = folder.unwrap_or_else(none);
        ui.set_text(
            ids::GUILD_MARKS_FOLDER,
            &last_letters(&folder, PATH_LETTERS),
        );
        ui.set_text(ids::GUILD_MARKS_WHY, &why);
        ui.set_visible(ids::GUILD_MARKS_PREVIEW, false);
        ui.put_home(ids::GUILD_MARKS);
        ui.set_visible(ids::GUILD_MARKS, true);
        ui.raise(ids::GUILD_MARKS);
    }

    /// The folder of the player's pictures, in words; none in a page.
    fn path(&self) -> Option<String> {
        let folder = self.folder.0.as_ref()?;
        Some(printable(&folder.display().to_string()))
    }

    fn pick_file(&mut self, ui: &mut Ui, row: usize) {
        let at = self.files.page * FILES + row;
        let Some(name) = self.files.names.get(at) else {
            return;
        };
        let (mark, why) = match self.folder.read(name) {
            Ok(mark) => (Some(mark.into()), ""),
            Err(error) => {
                say!("note: marks: {name}: {error:#}");
                (None, "It can't be read")
            }
        };
        ui.set_text(ids::GUILD_MARKS_WHY, why);
        self.files.picked = Some((at, mark));
    }

    fn update_marks(&mut self, ui: &mut Ui, pictures: &mut MarkPictures) {
        if !ui.is_visible(ids::GUILD_MARKS) {
            return;
        }
        // A long path's beginning shows under the pointer.
        if ui.is_hovered(ids::GUILD_MARKS_FOLDER)
            && let Some(path) = self.path()
        {
            ui.set_tooltip(vec![(path, DETAIL_COLOUR)]);
        }
        let files = &mut self.files;
        let pages = files.names.len().div_ceil(FILES).max(1);
        files.page = files.page.min(pages - 1);
        let picked = files.picked.as_ref().map(|(at, _)| *at);
        for (row, button) in ids::GUILD_MARKS_FILES.iter().enumerate() {
            let at = files.page * FILES + row;
            let name = files.names.get(at);
            ui.set_visible(button, name.is_some());
            if let Some(name) = name {
                ui.set_text(button, &first_letters(&printable(name), FILE_LETTERS));
                ui.set_latched(button, picked == Some(at));
            }
        }
        ui.set_visible(ids::GUILD_MARKS_EMPTY, files.names.is_empty());
        show_pages(
            ui,
            (
                ids::GUILD_MARKS_PREV,
                ids::GUILD_MARKS_PAGE,
                ids::GUILD_MARKS_NEXT,
            ),
            files.page,
            pages,
        );
        let mark = files.picked.as_ref().and_then(|(_, mark)| mark.as_ref());
        if let Some(mark) = mark {
            pictures.set(ui, PREVIEW, mark);
        }
        ui.set_visible(ids::GUILD_MARKS_PREVIEW, mark.is_some());
    }

    // What is shown.

    /// Hears what the windows answer to.
    pub fn on_event(&mut self, ui: &mut Ui, event: &Event) {
        // Whatever it refuses us, a rank's change may be it.
        if matches!(event, Event::GuildNotice { name, .. } if name.is_empty()) {
            self.edits = RankEdits::default();
        }
        match event {
            Event::GuildOffered { vid, level, gold } => {
                let (vid, level, gold) = (*vid, *level, *gold);
                self.offer = Some(Offer { vid, level, gold });
                let takes = format!("It costs {} gold, from level {level}.", grouped(gold));
                ui.set_text(ids::GUILD_NAME_TAKES, &takes);
                ui.set_text(ids::GUILD_NAME_STATUS, "");
                ui.set_text(ids::GUILD_NAME_VALUE, "");
                ui.put_home(ids::GUILD_NAME_WINDOW);
                ui.set_visible(ids::GUILD_NAME_WINDOW, true);
                ui.raise(ids::GUILD_NAME_WINDOW);
                ui.focus(ids::GUILD_NAME_VALUE);
            }
            Event::GuildJoined { .. } => self.end_offer(ui),
            // Of nobody else: about the guild we would found.
            Event::GuildNotice { name, .. } if name.is_empty() && self.offer.is_some() => {
                let line = guild_line(event, printable).unwrap_or_default();
                ui.set_text(ids::GUILD_NAME_STATUS, &line);
            }
            _ => {}
        }
    }

    /// Writes the guild into its windows, and asks the question of who has
    /// waited longest. What to send, if a change to a rank waited for its
    /// turn.
    pub fn update(
        &mut self,
        ui: &mut Ui,
        world: &World,
        pictures: &mut MarkPictures,
    ) -> Option<Command> {
        pictures.follow(ui, &world.guilds);
        self.guild.clone_from(&world.guild);
        let known = self.guild.as_ref().and_then(|g| world.guilds.get(&g.id));
        self.name = known.map(|known| known.name.clone()).unwrap_or_default();
        self.update_question(ui, world);
        // Who let us found one is out of sight.
        if self
            .offer
            .is_some_and(|offer| !world.entities.contains_key(&offer.vid))
        {
            self.end_offer(ui);
        }
        let Some(guild) = self.guild.clone() else {
            if ui.is_visible(ids::GUILD) {
                self.close(ui);
            }
            self.picked = None;
            self.edits = RankEdits::default();
            return None;
        };
        if self
            .picked
            .is_some_and(|number| !guild.members.contains_key(&number))
        {
            self.picked = None;
        }
        if self
            .giving
            .is_some_and(|number| !guild.leads() || !guild.members.contains_key(&number))
        {
            self.giving = None;
        }
        if !guild.leads() {
            self.stop_renaming(ui);
            self.edits = RankEdits::default();
        }
        let next = self.edits.next(&guild);
        self.update_marks(ui, pictures);
        if !ui.is_visible(ids::GUILD) {
            return next;
        }
        match self.tab {
            Tab::Info => self.show_info(ui, &guild, known, pictures),
            Tab::Board => self.show_board(ui, &guild),
            Tab::Members => self.show_members(ui, &guild),
            Tab::Ranks => show_ranks(ui, &guild, &self.edits),
        }
        self.show_giving(ui, &guild);
        next
    }

    fn update_question(&mut self, ui: &mut Ui, world: &World) {
        // One that is about nothing any more goes.
        let stands = match &self.question {
            None => true,
            Some(Question::Join(ask)) => world.guild_asks.contains(ask),
            Some(Question::Leave | Question::Disband) => self.guild.is_some(),
            Some(Question::Remove(member) | Question::HandOn(member)) => {
                self.member(*member).is_some()
            }
        };
        if !stands {
            self.question = None;
            ui.set_visible(ids::GUILD_QUESTION, false);
        }
        if self.question.is_none()
            && let Some(ask) = world.guild_asks.first()
        {
            self.ask(ui, Question::Join(ask.clone()));
        }
    }

    fn show_info(
        &self,
        ui: &mut Ui,
        guild: &Guild,
        known: Option<&KnownGuild>,
        pictures: &mut MarkPictures,
    ) {
        let mark = known.and_then(|known| known.mark.as_ref());
        if let Some(mark) = mark {
            pictures.set(ui, MARK, mark);
        }
        ui.set_visible(ids::GUILD_MARK, mark.is_some());
        let leader = guild.leader().map(|(_, leader)| printable(&leader.name));
        let levels: u32 = guild.members.values().map(|m| u32::from(m.level)).sum();
        let count = guild.members.len();
        let average = levels / u32::try_from(count).unwrap_or(1).max(1);
        let rank = guild.me().and_then(|me| guild.rank(me.rank));
        for (id, text) in [
            (ids::GUILD_NAME, printable(&self.name)),
            (ids::GUILD_LEADER, leader.unwrap_or_default()),
            (ids::GUILD_COUNT, format!("{count} / {}", guild.most)),
            (ids::GUILD_LEVEL, average.to_string()),
            (
                ids::GUILD_RANK,
                rank.map(|r| printable(&r.name)).unwrap_or_default(),
            ),
        ] {
            ui.set_text(id, &text);
        }
        let may = guild.rights().announce;
        ui.set_visible(ids::GUILD_CHOOSE_MARK, may);
        ui.set_visible(ids::GUILD_DROP_MARK, may && mark.is_some());
        ui.set_visible(ids::GUILD_LEAVE, !guild.leads());
        ui.set_visible(ids::GUILD_DISBAND, guild.leads());
    }

    fn show_board(&mut self, ui: &mut Ui, guild: &Guild) {
        let posts: Vec<u32> = guild.board.iter().map(|post| post.post).collect();
        let me = guild.me().map(|me| me.name.as_str());
        ui.set_visible(ids::GUILD_BOARD_EMPTY, guild.board.is_empty());
        ui.set_visible(ids::GUILD_ANNOUNCING, guild.rights().announce);
        for (row, id) in ids::GUILD_POSTS.iter().enumerate() {
            let take = button(&ids::GUILD_UNPOSTS, row);
            if self.posts.get(row) != posts.get(row) {
                // Held down over another message by now: no click.
                ui.unpress(take);
            }
            let post = guild.board.get(row);
            ui.set_visible(id, post.is_some());
            let Some(post) = post else {
                continue;
            };
            let text = printable(&post.text);
            ui.set_visible(button(&ids::GUILD_ANNOUNCED, row), post.announcement);
            ui.set_text(button(&ids::GUILD_WRITERS, row), &printable(&post.writer));
            let shown = first_letters(&text, TEXT_LETTERS);
            ui.set_text(button(&ids::GUILD_TEXTS, row), &shown);
            ui.set_visible(take, guild.leads() || me == Some(post.writer.as_str()));
            if shown != text && ui.is_hovered(button(&ids::GUILD_TEXTS, row)) {
                ui.set_tooltip(vec![(text, DETAIL_COLOUR)]);
            }
        }
        self.posts = posts;
    }

    fn show_members(&mut self, ui: &mut Ui, guild: &Guild) {
        let listed = guild.listed();
        let pages = listed.len().div_ceil(ROWS).max(1);
        self.page = self.page.min(pages - 1);
        let here: Vec<(u16, &GuildMember)> = listed
            .into_iter()
            .skip(self.page * ROWS)
            .take(ROWS)
            .collect();
        let rows: Vec<u16> = here.iter().map(|(number, _)| *number).collect();
        for (row, id) in ids::GUILD_MEMBERS.iter().enumerate() {
            let (pick, rerank) = (
                button(&ids::GUILD_PICKS, row),
                button(&ids::GUILD_RERANKS, row),
            );
            if self.rows.get(row) != rows.get(row) {
                // Held down over someone else's row by now: no click.
                ui.unpress(pick);
                ui.unpress(rerank);
            }
            let member = here.get(row);
            ui.set_visible(id, member.is_some());
            let Some((number, member)) = member else {
                continue;
            };
            let online = if member.online {
                "friend_online"
            } else {
                "friend_offline"
            };
            ui.set_look(button(&ids::GUILD_ONLINE, row), online);
            let rank = guild.rank(member.rank).map(|rank| printable(&rank.name));
            for (texts, text) in [
                (&ids::GUILD_WHO, first_letters(&printable(&member.name), 13)),
                (&ids::GUILD_RANKED, rank.unwrap_or_default()),
                (
                    &ids::GUILD_CLASSES,
                    job_name(member.class.into()).to_owned(),
                ),
                (&ids::GUILD_LEVELS, member.level.to_string()),
            ] {
                ui.set_text(button(texts, row), &text);
            }
            ui.set_visible(rerank, self.may_rank(*number));
        }
        self.rows = rows;
        show_pages(
            ui,
            (ids::GUILD_PREV, ids::GUILD_PAGE, ids::GUILD_NEXT),
            self.page,
            pages,
        );
        let picked = self.picked.filter(|number| *number != guild.you);
        let leader = picked
            .and_then(|n| guild.members.get(&n))
            .is_some_and(|m| m.rank == GUILD_LEADER);
        ui.set_visible(ids::GUILD_WHISPER, picked.is_some());
        ui.set_visible(
            ids::GUILD_REMOVE,
            picked.is_some() && !leader && guild.rights().remove,
        );
        let row = self.rows.iter().position(|n| Some(*n) == self.picked);
        let over =
            row.and_then(|row| place_of(ui, ids::GUILD_LIST, button(&ids::GUILD_PICKS, row)));
        put_over(ui, ids::GUILD_PICKED, over);
        let buttons = ids::GUILD_PICKS.iter().chain(&ids::GUILD_RERANKS);
        put_over_hovered(ui, ids::GUILD_LIST_OVER, ids::GUILD_LIST, buttons);
    }

    /// The ranks to give the member whose rank was clicked.
    fn show_giving(&self, ui: &mut Ui, guild: &Guild) {
        let member = self.giving.and_then(|number| guild.members.get(&number));
        ui.set_visible(ids::GUILD_GIVE, member.is_some());
        let Some(member) = member else {
            return;
        };
        for (place, button) in ids::GUILD_GIVES.iter().enumerate() {
            let rank = place as u8 + 1;
            let name = guild.rank(rank).map(|rank| printable(&rank.name));
            ui.set_text(button, &format!("{rank}. {}", name.unwrap_or_default()));
            ui.set_latched(button, member.rank == rank);
        }
    }
}

fn right_to_invite(rights: &mut GuildRights) -> &mut bool {
    &mut rights.invite
}

fn right_to_remove(rights: &mut GuildRights) -> &mut bool {
    &mut rights.remove
}

fn right_to_announce(rights: &mut GuildRights) -> &mut bool {
    &mut rights.announce
}

/// Writes the ranks into their tab, as the leader's changes make them.
fn show_ranks(ui: &mut Ui, guild: &Guild, edits: &RankEdits) {
    let leads = guild.leads();
    for place in 0..ids::GUILD_RENAMES.len() {
        let Some(rank) = edits.to_be(guild, place as u8 + 1) else {
            continue;
        };
        ui.set_text(
            button(&ids::GUILD_RANK_NAMES, place),
            &printable(&rank.name),
        );
        ui.set_visible(button(&ids::GUILD_RENAMES, place), leads);
        // The leader's own rights stay.
        let changes = leads && place > 0;
        for (buttons, checks, on) in [
            (
                &ids::GUILD_INVITES,
                &ids::GUILD_INVITES_ON,
                rank.rights.invite,
            ),
            (
                &ids::GUILD_REMOVES,
                &ids::GUILD_REMOVES_ON,
                rank.rights.remove,
            ),
            (
                &ids::GUILD_ANNOUNCES,
                &ids::GUILD_ANNOUNCES_ON,
                rank.rights.announce,
            ),
        ] {
            ui.set_visible(button(buttons, place), changes);
            ui.set_latched(button(buttons, place), on);
            ui.set_visible(button(checks, place), on);
        }
    }
    let buttons = ids::GUILD_RENAMES
        .iter()
        .chain(&ids::GUILD_INVITES)
        .chain(&ids::GUILD_REMOVES)
        .chain(&ids::GUILD_ANNOUNCES);
    put_over_hovered(ui, ids::GUILD_RANKS_OVER, ids::GUILD_RANKS, buttons);
}

/// The id at `place` of a row of them.
fn button(buttons: &[&'static str], place: usize) -> &'static str {
    buttons.get(place).copied().unwrap_or_default()
}

/// What is written in a field, without the spaces around it.
fn field(ui: &Ui, id: &str) -> String {
    ui.text(id).unwrap_or_default().trim().to_owned()
}

/// Where node `id` is in `page`, and its size, in layout pixels.
fn place_of(ui: &Ui, page: &str, id: &str) -> Option<((f32, f32), (f32, f32))> {
    let (page, node) = (ui.rect(page)?, ui.rect(id)?);
    let scale = ui.scale();
    Some((
        ((node.x - page.x) / scale, (node.y - page.y) / scale),
        (node.w / scale, node.h / scale),
    ))
}

fn put_over(ui: &mut Ui, id: &str, place: Option<((f32, f32), (f32, f32))>) {
    ui.set_visible(id, place.is_some());
    if let Some((pos, (width, height))) = place {
        ui.set_pos(id, pos);
        ui.set_size(id, (Length::Px(width), Length::Px(height)));
    }
}

/// Puts `id` over the one of `buttons` the pointer is on, if any.
fn put_over_hovered<'a>(
    ui: &mut Ui,
    id: &str,
    page: &str,
    mut buttons: impl Iterator<Item = &'a &'static str>,
) {
    let hovered = buttons.find(|button| ui.is_hovered(button));
    let place = hovered.and_then(|button| place_of(ui, page, button));
    put_over(ui, id, place);
}

/// The arrows and the page's number, when there is more than one.
fn show_pages(ui: &mut Ui, (prev, text, next): (&str, &str, &str), page: usize, pages: usize) {
    ui.set_visible(prev, page > 0);
    ui.set_visible(next, page + 1 < pages);
    let shown = if pages > 1 {
        format!("{} / {pages}", page + 1)
    } else {
        String::new()
    };
    ui.set_text(text, &shown);
}

/// `text`, or as much of its beginning as `letters` hold.
fn first_letters(text: &str, letters: usize) -> String {
    if text.chars().count() <= letters {
        return text.to_owned();
    }
    let mut short: String = text.chars().take(letters.saturating_sub(1)).collect();
    short.push('\u{2026}');
    short
}

/// `text`, or as much of its end as `letters` hold.
fn last_letters(text: &str, letters: usize) -> String {
    let count = text.chars().count();
    if count <= letters {
        return text.to_owned();
    }
    let end: String = text.chars().skip(count - letters + 1).collect();
    format!("\u{2026}{end}")
}

/// The chat line for something that happened to our guild or to what we
/// asked about one; none for what a question or the window shows by itself.
/// `say` makes a name fit to show.
pub(crate) fn guild_line(event: &Event, say: impl Fn(&str) -> String) -> Option<String> {
    Some(match event {
        Event::GuildJoined { name } => format!("You are in the guild {} now.", say(name)),
        Event::GuildMember { name, change } => {
            let name = say(name);
            match change {
                GuildChange::Joined => format!("{name} joined your guild."),
                GuildChange::Left => format!("{name} left your guild."),
                GuildChange::Removed => format!("{name} was removed from your guild."),
                GuildChange::Leads => format!("{name} leads your guild now."),
                GuildChange::Rank(rank) => format!("{name} has the rank {} now.", say(rank)),
                GuildChange::Online | GuildChange::Offline => return None,
            }
        }
        Event::GuildEnded { name, end } => {
            let name = say(name);
            match end {
                GuildEnd::Disbanded => format!("The guild {name} was disbanded."),
                GuildEnd::Left => format!("You left the guild {name}."),
                GuildEnd::Removed => format!("You were removed from the guild {name}."),
                GuildEnd::Other(why) => format!("You are in the guild {name} no more ({why})."),
            }
        }
        Event::GuildNotice { name, notice } => notice_line(&say(name), name.is_empty(), *notice)?,
        _ => return None,
    })
}

fn notice_line(name: &str, ours: bool, notice: GuildNotice) -> Option<String> {
    Some(match notice {
        GuildNotice::Invited => {
            format!("You invited {name} to your guild: waiting for an answer.")
        }
        GuildNotice::NotFound => "That player is not here.".to_owned(),
        GuildNotice::InGuild if ours => "You are in a guild already.".to_owned(),
        GuildNotice::InGuild => format!("{name} is in a guild already."),
        GuildNotice::NoRight => "Your rank may not do that.".to_owned(),
        GuildNotice::Full => "The guild is full.".to_owned(),
        GuildNotice::OtherEmpire => format!("{name} is of another empire."),
        GuildNotice::TooMany if ours => "Too much at once: wait a little.".to_owned(),
        GuildNotice::TooMany => format!("Too many wait for an answer of {name}."),
        GuildNotice::Declined => format!("{name} declined your invitation."),
        GuildNotice::Unanswered => format!("{name} did not answer your invitation."),
        // The question goes by itself.
        GuildNotice::Ended => return None,
        GuildNotice::Refused => format!("{name} takes no invitations to guilds."),
        GuildNotice::BadName => {
            "A name is up to 12 letters and digits, a guild's at least 2.".to_owned()
        }
        GuildNotice::NameTaken => "Another guild has that name.".to_owned(),
        GuildNotice::LowLevel => "Your level is too low to found a guild.".to_owned(),
        GuildNotice::LittleGold => "You have not enough gold for a guild.".to_owned(),
        GuildNotice::NotNow => "Not now: try again in a moment.".to_owned(),
        GuildNotice::Leads => "You lead the guild: hand it on or disband it to leave.".to_owned(),
        GuildNotice::Other(notice) => format!("The guild: {notice}."),
    })
}

#[cfg(test)]
mod tests {
    use m2_core::{GUILD_RANKS, GuildPost};
    use m2_ui::{Fonts, Layout, Skins, UiEvent};

    use super::*;
    use crate::interface::{GUILD, SKIN};

    const ID: u32 = 7;

    fn ui() -> Ui {
        let mut ui = Ui::new(Skins::parse(SKIN).unwrap(), Fonts::empty());
        ui.add(&Layout::parse(GUILD).unwrap()).unwrap();
        ui.layout(1280.0, 800.0);
        ui
    }

    fn member(name: &str, rank: u8, online: bool) -> GuildMember {
        GuildMember {
            name: name.to_owned(),
            class: 3,
            level: 40,
            rank,
            online,
        }
    }

    fn post(number: u32, writer: &str, text: &str, announcement: bool) -> GuildPost {
        GuildPost {
            post: number,
            writer: writer.to_owned(),
            text: text.to_owned(),
            announcement,
        }
    }

    /// Ann leads Bob, of rank 2, who may invite and remove, and Cid, of the
    /// lowest, out of the game; we are number `you`.
    fn world(you: u16) -> World {
        let rights = |rank| GuildRights {
            invite: rank <= 2,
            remove: rank <= 2,
            announce: rank == 1,
        };
        let ranks = (1..=GUILD_RANKS).map(|rank| GuildRank {
            name: format!("Rank {rank}"),
            rights: rights(rank),
        });
        let mut world = World {
            guild: Some(Guild {
                id: ID,
                you,
                most: 32,
                ranks: ranks.collect(),
                members: [
                    (1, member("Ann", 1, true)),
                    (2, member("Bob", 2, true)),
                    (3, member("Cid", 15, false)),
                ]
                .into(),
                board: vec![
                    post(
                        5,
                        "Bob",
                        "See you all at the bridge, and bring potions",
                        false,
                    ),
                    post(4, "Ann", "At eight", true),
                ],
            }),
            ..World::default()
        };
        let known = KnownGuild {
            name: "Wolves".to_owned(),
            mark: None,
        };
        world.guilds.insert(ID, known);
        world
    }

    struct Game {
        ui: Ui,
        window: GuildWindow,
        pictures: MarkPictures,
    }

    /// The window open on `world`.
    fn open(world: &World) -> Game {
        let mut game = Game {
            ui: ui(),
            window: GuildWindow::new(),
            pictures: MarkPictures::default(),
        };
        game.update(world);
        assert_eq!(game.window.toggle(&mut game.ui), None);
        game.update(world);
        game
    }

    impl Game {
        fn update(&mut self, world: &World) -> Option<Command> {
            let sent = self.window.update(&mut self.ui, world, &mut self.pictures);
            self.ui.layout(1280.0, 800.0);
            sent
        }

        /// Clicks the middle of `id`, as the pointer would, which a button
        /// that is hidden or covered doesn't feel.
        fn click(&mut self, world: &World, id: &str) -> Vec<Command> {
            let rect = self.ui.rect(id).unwrap();
            self.ui
                .pointer_moved(rect.x + rect.w / 2.0, rect.y + rect.h / 2.0);
            self.ui.press();
            self.ui.release();
            let events = self.ui.take_events();
            assert_eq!(events, [UiEvent::Clicked(id.to_owned())]);
            let actions = self.window.clicked(&mut self.ui, id).expect(id);
            assert_eq!(self.update(world), None, "only an answer lets one go");
            let command = |action| match action {
                FriendAction::Command(command) => command,
                FriendAction::Whisper(name) => panic!("whisper to {name}"),
            };
            actions.into_iter().map(command).collect()
        }

        fn shows(&self, id: &str) -> bool {
            self.ui.is_visible(id)
        }

        fn text(&self, id: &str) -> &str {
            self.ui.text(id).unwrap()
        }
    }

    #[test]
    fn without_a_guild_there_is_no_window() {
        let (mut ui, mut window) = (ui(), GuildWindow::new());
        let mut pictures = MarkPictures::default();
        window.update(&mut ui, &World::default(), &mut pictures);
        assert!(window.toggle(&mut ui).is_some());
        assert!(!ui.is_visible(ids::GUILD));
        // One that ends takes its window and its question away.
        let world = world(1);
        let mut game = open(&world);
        game.click(&world, ids::GUILD_DISBAND);
        assert!(game.shows(ids::GUILD) && game.shows(ids::GUILD_QUESTION));
        game.update(&World::default());
        assert!(!game.shows(ids::GUILD) && !game.shows(ids::GUILD_QUESTION));
    }

    #[test]
    fn the_first_tab_says_what_it_is() {
        let mut world = world(1);
        let mut game = open(&world);
        for (id, text) in [
            (ids::GUILD_NAME, "Wolves"),
            (ids::GUILD_LEADER, "Ann"),
            (ids::GUILD_COUNT, "3 / 32"),
            (ids::GUILD_LEVEL, "40"),
            (ids::GUILD_RANK, "Rank 1"),
        ] {
            assert_eq!(game.text(id), text, "{id}");
        }
        assert!(!game.shows(ids::GUILD_MARK) && !game.shows(ids::GUILD_DROP_MARK));
        assert!(game.shows(ids::GUILD_CHOOSE_MARK));
        // With a mark it shows, and can be taken off.
        world.guilds.get_mut(&ID).unwrap().mark = Some(vec![9; 768].into());
        game.update(&world);
        assert!(game.shows(ids::GUILD_MARK));
        assert_eq!(game.pictures.take().len(), 2);
        assert_eq!(
            game.click(&world, ids::GUILD_DROP_MARK),
            [Command::SetGuildMark { mark: Vec::new() }]
        );
        // The leader disbands it, after a question; another leaves it.
        assert!(!game.shows(ids::GUILD_LEAVE));
        assert!(game.click(&world, ids::GUILD_DISBAND).is_empty());
        assert_eq!(game.text(ids::GUILD_QUESTION_TEXT), "Disband Wolves?");
        assert!(game.click(&world, ids::GUILD_QUESTION_NO).is_empty());
        game.click(&world, ids::GUILD_DISBAND);
        assert_eq!(
            game.click(&world, ids::GUILD_QUESTION_YES),
            [Command::DisbandGuild]
        );
        let world = self::world(3);
        let mut game = open(&world);
        assert!(!game.shows(ids::GUILD_DISBAND) && !game.shows(ids::GUILD_CHOOSE_MARK));
        game.click(&world, ids::GUILD_LEAVE);
        assert_eq!(
            game.click(&world, ids::GUILD_QUESTION_YES),
            [Command::LeaveGuild]
        );
    }

    #[test]
    fn the_board_is_written_on_and_cleared() {
        let world = world(2);
        let mut game = open(&world);
        game.click(&world, ids::GUILD_TAB_BOARD);
        assert!(game.shows(ids::GUILD_BOARD) && !game.shows(ids::GUILD_INFO));
        assert!(game.shows(ids::GUILD_POSTS[1]) && !game.shows(ids::GUILD_POSTS[2]));
        assert_eq!(game.text(ids::GUILD_WRITERS[0]), "Bob");
        // What a row has no room for shows under the pointer.
        let short = game.text(ids::GUILD_TEXTS[0]).to_owned();
        assert_eq!(short.chars().count(), TEXT_LETTERS);
        assert!(short.ends_with('\u{2026}'));
        let rect = game.ui.rect(ids::GUILD_TEXTS[0]).unwrap();
        game.ui.pointer_moved(rect.x + 3.0, rect.y + 3.0);
        game.update(&world);
        let whole = "See you all at the bridge, and bring potions";
        assert_eq!(game.ui.tooltip()[0].0, whole);
        // An announcement has its mark. Ours can be taken off, others' not.
        assert!(!game.shows(ids::GUILD_ANNOUNCED[0]) && game.shows(ids::GUILD_ANNOUNCED[1]));
        assert!(!game.shows(ids::GUILD_UNPOSTS[1]));
        assert_eq!(
            game.click(&world, ids::GUILD_UNPOSTS[0]),
            [Command::RemoveGuildPost { post: 5 }]
        );
        // The leader takes any.
        let leads = self::world(1);
        game.update(&leads);
        assert_eq!(
            game.click(&leads, ids::GUILD_UNPOSTS[1]),
            [Command::RemoveGuildPost { post: 4 }]
        );
        // Written by the button and by Enter; nothing but spaces isn't.
        for (typed, text, announcement) in [
            ("  hello ", "hello", false),
            ("! tonight", "tonight", true),
            ("no! way", "no! way", false),
        ] {
            game.ui.set_text(ids::GUILD_WRITE, typed);
            let text = text.to_owned();
            assert_eq!(
                game.click(&world, ids::GUILD_POST_BUTTON),
                [Command::PostToGuild { text, announcement }]
            );
            assert_eq!(game.text(ids::GUILD_WRITE), "");
        }
        for blank in ["", "   ", "!", "! "] {
            game.ui.set_text(ids::GUILD_WRITE, blank);
            let sent = game.window.submitted(&mut game.ui, ids::GUILD_WRITE);
            assert_eq!(sent, Some(None), "{blank:?}");
        }
        // No longer than a message may be, the `!` not counted.
        game.ui
            .set_text(ids::GUILD_WRITE, &format!("!{}", "x".repeat(50)));
        let sent = game.window.submitted(&mut game.ui, ids::GUILD_WRITE);
        let text = "x".repeat(GUILD_POST);
        let announcement = true;
        assert_eq!(
            sent,
            Some(Some(Command::PostToGuild { text, announcement }))
        );
        // Whoever may not announce isn't told how.
        assert!(!game.shows(ids::GUILD_ANNOUNCING) || world.guild.unwrap().rights().announce);
    }

    #[test]
    fn an_x_held_while_the_board_moves_takes_nothing_off() {
        let mut world = world(1);
        let mut game = open(&world);
        game.click(&world, ids::GUILD_TAB_BOARD);
        let rect = game.ui.rect(ids::GUILD_UNPOSTS[0]).unwrap();
        game.ui.pointer_moved(rect.x + 5.0, rect.y + 5.0);
        game.ui.press();
        let board = &mut world.guild.as_mut().unwrap().board;
        board.insert(0, post(6, "Cid", "new", false));
        game.update(&world);
        game.ui.release();
        assert_eq!(game.ui.take_events(), []);
    }

    #[test]
    fn members_are_listed_picked_and_removed() {
        let world = world(2);
        let mut game = open(&world);
        game.click(&world, ids::GUILD_TAB_LIST);
        let names: Vec<&str> = (0..3).map(|row| game.text(ids::GUILD_WHO[row])).collect();
        assert_eq!(names, ["Ann", "Bob", "Cid"]);
        assert!(!game.shows(ids::GUILD_MEMBERS[3]));
        assert_eq!(game.text(ids::GUILD_RANKED[2]), "Rank 15");
        assert_eq!(game.text(ids::GUILD_CLASSES[2]), job_name(3));
        assert_eq!(game.text(ids::GUILD_LEVELS[2]), "40");
        // Only the leader gives ranks.
        assert!(!game.shows(ids::GUILD_RERANKS[2]));
        // The one picked can be whispered to, and removed unless it leads;
        // we are neither.
        assert!(!game.shows(ids::GUILD_WHISPER) && !game.shows(ids::GUILD_PICKED));
        for (row, whisper, remove) in [(0, true, false), (1, false, false), (2, true, true)] {
            game.click(&world, ids::GUILD_PICKS[row]);
            assert!(game.shows(ids::GUILD_PICKED));
            let shown = (
                game.shows(ids::GUILD_WHISPER),
                game.shows(ids::GUILD_REMOVE),
            );
            assert_eq!(shown, (whisper, remove), "{row}");
        }
        let (over, row) = (
            game.ui.rect(ids::GUILD_PICKED).unwrap(),
            game.ui.rect(ids::GUILD_PICKS[2]).unwrap(),
        );
        assert_eq!(
            (over.x, over.y, over.w, over.h),
            (row.x, row.y, row.w, row.h)
        );
        assert_eq!(
            game.window.clicked(&mut game.ui, ids::GUILD_WHISPER),
            Some(vec![FriendAction::Whisper("Cid".to_owned())])
        );
        assert!(game.click(&world, ids::GUILD_REMOVE).is_empty());
        assert_eq!(
            game.text(ids::GUILD_QUESTION_TEXT),
            "Remove Cid from Wolves?"
        );
        assert_eq!(
            game.click(&world, ids::GUILD_QUESTION_YES),
            [Command::RemoveFromGuild { member: 3 }]
        );
        // Gone by itself meanwhile: nobody is picked, and the question goes.
        game.click(&world, ids::GUILD_REMOVE);
        let mut without = world.clone();
        without.guild.as_mut().unwrap().members.remove(&3);
        game.update(&without);
        assert!(!game.shows(ids::GUILD_QUESTION) && !game.shows(ids::GUILD_PICKED));
    }

    #[test]
    fn more_members_than_rows_come_in_pages() {
        let mut world = world(1);
        let members = &mut world.guild.as_mut().unwrap().members;
        for number in 4..=30 {
            members.insert(number, member(&format!("M{number:02}"), 15, true));
        }
        let mut game = open(&world);
        game.click(&world, ids::GUILD_TAB_LIST);
        assert_eq!(game.text(ids::GUILD_PAGE), "1 / 3");
        assert!(!game.shows(ids::GUILD_PREV));
        game.click(&world, ids::GUILD_NEXT);
        game.click(&world, ids::GUILD_NEXT);
        assert_eq!(game.text(ids::GUILD_PAGE), "3 / 3");
        assert!(!game.shows(ids::GUILD_NEXT));
        assert!(game.shows(ids::GUILD_MEMBERS[5]) && !game.shows(ids::GUILD_MEMBERS[6]));
        // Fewer of them: the last page there is.
        let fewer = self::world(1);
        game.update(&fewer);
        assert_eq!(game.text(ids::GUILD_PAGE), "");
        assert_eq!(game.text(ids::GUILD_WHO[0]), "Ann");
    }

    #[test]
    fn the_leader_gives_ranks_and_hands_the_guild_on() {
        let world = world(1);
        let mut game = open(&world);
        game.click(&world, ids::GUILD_TAB_LIST);
        // Not one's own.
        assert!(!game.shows(ids::GUILD_RERANKS[0]));
        assert!(game.click(&world, ids::GUILD_RERANKS[2]).is_empty());
        assert!(game.shows(ids::GUILD_GIVE));
        assert_eq!(game.text(ids::GUILD_GIVES[3]), "4. Rank 4");
        assert_eq!(
            game.click(&world, ids::GUILD_GIVES[3]),
            [Command::SetMemberRank { member: 3, rank: 4 }]
        );
        assert!(!game.shows(ids::GUILD_GIVE));
        // The one it has already changes nothing.
        game.click(&world, ids::GUILD_RERANKS[2]);
        assert!(game.click(&world, ids::GUILD_GIVES[14]).is_empty());
        // The first is the leader's: a question first.
        game.click(&world, ids::GUILD_RERANKS[1]);
        assert!(game.click(&world, ids::GUILD_GIVES[0]).is_empty());
        let asked = game.text(ids::GUILD_QUESTION_TEXT);
        assert_eq!(asked, "Make Bob the leader of Wolves?");
        assert_eq!(
            game.click(&world, ids::GUILD_QUESTION_YES),
            [Command::SetMemberRank { member: 2, rank: 1 }]
        );
        // Escape shuts the ranks first, then the window.
        game.click(&world, ids::GUILD_RERANKS[1]);
        assert!(game.window.cancel(&mut game.ui));
        game.update(&world);
        assert!(!game.shows(ids::GUILD_GIVE) && game.shows(ids::GUILD));
        assert!(game.window.cancel(&mut game.ui));
        assert!(!game.shows(ids::GUILD) && !game.window.cancel(&mut game.ui));
    }

    #[test]
    fn the_leader_names_the_ranks_and_says_what_they_may() {
        let world = world(1);
        let mut game = open(&world);
        game.click(&world, ids::GUILD_TAB_RANKS);
        assert_eq!(game.text(ids::GUILD_RANK_NAMES[14]), "Rank 15");
        assert!(game.shows(ids::GUILD_INVITES_ON[1]) && !game.shows(ids::GUILD_INVITES_ON[2]));
        assert!(!game.shows(ids::GUILD_ANNOUNCES_ON[1]));
        let set = |rank: u8, name: &str, bits| Command::SetGuildRank {
            rank,
            name: name.to_owned(),
            rights: GuildRights::from_wire(bits),
        };
        let now = GuildRights::to_wire;
        let second = now(world.guild.as_ref().unwrap().rank(2).unwrap().rights);
        for (buttons, bit) in [
            (&ids::GUILD_INVITES, 1),
            (&ids::GUILD_REMOVES, 2),
            (&ids::GUILD_ANNOUNCES, 4),
        ] {
            // Each turns its own right over, and no other.
            for (place, name, now) in [(1, "Rank 2", second), (4, "Rank 5", 0)] {
                let mut game = open(&world);
                game.click(&world, ids::GUILD_TAB_RANKS);
                let rank = place as u8 + 1;
                let sent = game.click(&world, buttons[place]);
                assert_eq!(sent, [set(rank, name, now ^ bit)]);
            }
            // The leader's stay.
            assert!(!game.shows(buttons[0]));
        }
        // A new name, over the old one, chosen whole.
        game.click(&world, ids::GUILD_RENAMES[2]);
        let (field, row) = (
            game.ui.rect(ids::GUILD_RENAME).unwrap(),
            game.ui.rect(ids::GUILD_RENAMES[2]).unwrap(),
        );
        assert_eq!((field.x, field.y), (row.x, row.y));
        assert_eq!(game.ui.focused(), Some(ids::GUILD_RENAME_NAME));
        game.ui.text_input("Scouts");
        assert_eq!(game.text(ids::GUILD_RENAME_NAME), "Scouts");
        let sent = game.window.submitted(&mut game.ui, ids::GUILD_RENAME_NAME);
        assert_eq!(sent, Some(Some(set(3, "Scouts", 0))));
        assert!(!game.shows(ids::GUILD_RENAME));
        // The same name again, or none, changes nothing.
        for name in ["Rank 3", "  "] {
            game.click(&world, ids::GUILD_RENAMES[2]);
            game.ui.set_text(ids::GUILD_RENAME_NAME, name);
            let sent = game.window.submitted(&mut game.ui, ids::GUILD_RENAME_NAME);
            assert_eq!(sent, Some(None), "{name:?}");
        }
        // Whoever doesn't lead looks at them.
        let other = self::world(2);
        game.click(&world, ids::GUILD_RENAMES[2]);
        game.update(&other);
        assert!(!game.shows(ids::GUILD_RENAME) && !game.shows(ids::GUILD_RENAMES[2]));
        assert!(!game.shows(ids::GUILD_INVITES[1]) && game.shows(ids::GUILD_INVITES_ON[1]));
    }

    /// The server's answer to `sent`, in `world`.
    fn answered(world: &mut World, sent: Command) {
        let Command::SetGuildRank { rank, name, rights } = sent else {
            panic!("{sent:?}");
        };
        let ranks = &mut world.guild.as_mut().unwrap().ranks;
        ranks[usize::from(rank) - 1] = GuildRank { name, rights };
    }

    #[test]
    fn changes_to_ranks_all_hold_however_late_the_answers() {
        // Names and rights of ranks 3 and 4, changed in turn: a right of one
        // and its name, both ranks and the first again, a right turned over
        // twice and then another.
        let invite = |place: usize| ids::GUILD_INVITES[place];
        let (remove, rename) = (ids::GUILD_REMOVES[2], ids::GUILD_RENAMES[2]);
        for (clicks, third, fourth) in [
            ([rename, invite(2), remove, invite(2)], ("Scouts", 2), 0),
            ([invite(2), invite(3), remove, rename], ("Scouts", 3), 1),
            ([invite(2), invite(2), remove, invite(3)], ("Rank 3", 2), 1),
        ] {
            // An answer comes after each click that its bit says.
            for late in 0..16 {
                let mut world = world(1);
                let mut game = open(&world);
                let mut under_way: Vec<Command> = Vec::new();
                game.update(&world);
                game.window.show_tab(&mut game.ui, Tab::Ranks);
                game.update(&world);
                for (at, button) in clicks.into_iter().enumerate() {
                    under_way.extend(game.click(&world, button));
                    if button == rename {
                        game.ui.set_text(ids::GUILD_RENAME_NAME, "Scouts");
                        let named = game.window.submitted(&mut game.ui, ids::GUILD_RENAME_NAME);
                        under_way.extend(named.unwrap());
                        game.update(&world);
                    }
                    assert!(under_way.len() <= 1, "one at a time");
                    if late >> at & 1 == 1
                        && let Some(sent) = under_way.pop()
                    {
                        answered(&mut world, sent);
                        under_way.extend(game.update(&world));
                    }
                }
                // What is asked for shows at once, and is so in the end.
                assert_eq!(game.text(ids::GUILD_RANK_NAMES[2]), third.0);
                assert_eq!(game.shows(ids::GUILD_REMOVES_ON[2]), third.1 & 2 != 0);
                while let Some(sent) = under_way.pop() {
                    answered(&mut world, sent);
                    under_way.extend(game.update(&world));
                }
                let ranks = &world.guild.as_ref().unwrap().ranks;
                let rank = |place: usize| {
                    let GuildRank { name, rights } = &ranks[place];
                    (name.as_str(), rights.to_wire())
                };
                assert_eq!((rank(2), rank(3)), (third, ("Rank 4", fourth)), "{late}");
            }
        }
    }

    #[test]
    fn a_change_the_server_refuses_is_forgotten_with_those_after_it() {
        let world = world(1);
        let mut game = open(&world);
        game.click(&world, ids::GUILD_TAB_RANKS);
        assert_eq!(game.click(&world, ids::GUILD_INVITES[2]).len(), 1);
        assert_eq!(game.click(&world, ids::GUILD_REMOVES[3]), []);
        assert!(game.shows(ids::GUILD_INVITES_ON[2]) && game.shows(ids::GUILD_REMOVES_ON[3]));
        // Of a player, it is about something else.
        let notice = |name: &str, notice| Event::GuildNotice {
            name: name.to_owned(),
            notice,
        };
        let declined = notice("Bob", GuildNotice::Declined);
        game.window.on_event(&mut game.ui, &declined);
        game.update(&world);
        assert!(game.shows(ids::GUILD_INVITES_ON[2]));
        let refused = notice("", GuildNotice::TooMany);
        game.window.on_event(&mut game.ui, &refused);
        assert_eq!(game.update(&world), None);
        assert!(!game.shows(ids::GUILD_INVITES_ON[2]) && !game.shows(ids::GUILD_REMOVES_ON[3]));
        // The next one begins from what the rank has.
        let sent = game.click(&world, ids::GUILD_REMOVES[2]);
        let rights = GuildRights::from_wire(2);
        let name = "Rank 3".to_owned();
        assert_eq!(
            sent,
            [Command::SetGuildRank {
                rank: 3,
                name,
                rights
            }]
        );
    }

    #[test]
    fn an_invitation_is_answered_once() {
        let mut world = World::default();
        let ask = |name: &str| GuildAsk {
            name: name.to_owned(),
            guild: "Wolves".to_owned(),
        };
        world.guild_asks = vec![ask("Ann"), ask("Dee")];
        let mut game = Game {
            ui: ui(),
            window: GuildWindow::new(),
            pictures: MarkPictures::default(),
        };
        game.update(&world);
        let text = "Ann invites you to the guild Wolves.";
        assert_eq!(game.text(ids::GUILD_QUESTION_TEXT), text);
        let answer = |name: &str, accept| Command::AnswerGuild {
            name: name.to_owned(),
            accept,
        };
        // The world answered has it no more: the next one is asked.
        let mut after = world.clone();
        after.guild_asks.remove(0);
        let sent = game.click(&after, ids::GUILD_QUESTION_YES);
        assert_eq!(sent, [answer("Ann", true)]);
        assert!(game.text(ids::GUILD_QUESTION_TEXT).starts_with("Dee "));
        // Escape says no; taken back, the question goes by itself.
        let no = game.window.cancel_question(&mut game.ui);
        assert_eq!(no, Some(Some(answer("Dee", false))));
        game.update(&after);
        assert!(game.shows(ids::GUILD_QUESTION));
        game.update(&World::default());
        assert!(!game.shows(ids::GUILD_QUESTION));
        assert_eq!(game.window.cancel_question(&mut game.ui), None);
    }

    #[test]
    fn founding_one_asks_for_its_name_and_says_why_not() {
        let mut world = World::default();
        let registrar =
            crate::play::preview_entity(0, 0, m2_core::Point::new(0, 0), m2_core::Millis(0));
        world.entities.insert(9, registrar);
        let mut game = Game {
            ui: ui(),
            window: GuildWindow::new(),
            pictures: MarkPictures::default(),
        };
        let offered = Event::GuildOffered {
            vid: 9,
            level: 40,
            gold: 200_000,
        };
        game.window.on_event(&mut game.ui, &offered);
        game.update(&world);
        assert!(game.shows(ids::GUILD_NAME_WINDOW));
        let takes = game.text(ids::GUILD_NAME_TAKES);
        assert_eq!(takes, "It costs 200,000 gold, from level 40.");
        assert!(game.click(&world, ids::GUILD_NAME_OK).is_empty());
        game.ui.set_text(ids::GUILD_NAME_VALUE, " Wolves ");
        let name = "Wolves".to_owned();
        let found = Command::FoundGuild { vid: 9, name };
        assert_eq!(game.click(&world, ids::GUILD_NAME_OK), [found]);
        // Why not shows there, and the window stays for another name.
        let taken = Event::GuildNotice {
            name: String::new(),
            notice: GuildNotice::NameTaken,
        };
        game.window.on_event(&mut game.ui, &taken);
        game.update(&world);
        assert!(game.shows(ids::GUILD_NAME_WINDOW));
        let why = game.text(ids::GUILD_NAME_STATUS);
        assert_eq!(why, "Another guild has that name.");
        // Founded, it goes; and so when the NPC is out of sight.
        let name = "Wolves".to_owned();
        game.window
            .on_event(&mut game.ui, &Event::GuildJoined { name });
        assert!(!game.shows(ids::GUILD_NAME_WINDOW));
        game.window.on_event(&mut game.ui, &offered);
        world.entities.clear();
        game.update(&world);
        assert!(!game.shows(ids::GUILD_NAME_WINDOW));
        // Escape in its field, and outside it.
        game.window.on_event(&mut game.ui, &offered);
        game.window.cancelled(&mut game.ui, ids::GUILD_NAME_VALUE);
        assert!(!game.shows(ids::GUILD_NAME_WINDOW));
        game.window.on_event(&mut game.ui, &offered);
        assert_eq!(game.window.cancel_question(&mut game.ui), Some(None));
        assert!(!game.shows(ids::GUILD_NAME_WINDOW));
    }

    #[test]
    fn a_mark_is_picked_from_the_players_pictures() {
        let dir = std::env::temp_dir().join(format!("openm2-guild-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let red = m2_formats::RgbaImage::filled(16, 12, [200, 0, 0, 255]).unwrap();
        for number in 1..=9 {
            let png = m2_render::png::encode(&red).unwrap();
            std::fs::write(dir.join(format!("{number}.png")), png).unwrap();
        }
        std::fs::write(dir.join("10.png"), "no picture").unwrap();
        let world = world(1);
        let mut game = open(&world);
        game.window.set_folder(MarkFolder(Some(dir.clone())));
        game.click(&world, ids::GUILD_CHOOSE_MARK);
        assert!(game.shows(ids::GUILD_MARKS) && !game.shows(ids::GUILD_MARKS_EMPTY));
        assert_eq!(game.text(ids::GUILD_MARKS_FILES[1]), "2.png");
        // None picked yet: OK does nothing.
        assert!(game.click(&world, ids::GUILD_MARKS_OK).is_empty());
        assert!(game.shows(ids::GUILD_MARKS) && !game.shows(ids::GUILD_MARKS_PREVIEW));
        // One that can't be read says so.
        game.click(&world, ids::GUILD_MARKS_NEXT);
        assert_eq!(game.text(ids::GUILD_MARKS_FILES[1]), "10.png");
        game.click(&world, ids::GUILD_MARKS_FILES[1]);
        assert_eq!(game.text(ids::GUILD_MARKS_WHY), "It can't be read");
        assert!(game.click(&world, ids::GUILD_MARKS_OK).is_empty());
        game.click(&world, ids::GUILD_MARKS_FILES[0]);
        assert_eq!(game.text(ids::GUILD_MARKS_WHY), "");
        assert!(game.shows(ids::GUILD_MARKS_PREVIEW));
        assert_eq!(
            game.click(&world, ids::GUILD_MARKS_OK),
            [Command::SetGuildMark {
                mark: red.pixels().to_vec()
            }]
        );
        assert!(!game.shows(ids::GUILD_MARKS));
        // Where they are, whole under the pointer.
        game.click(&world, ids::GUILD_CHOOSE_MARK);
        let rect = game.ui.rect(ids::GUILD_MARKS_FOLDER).unwrap();
        game.ui.pointer_moved(rect.x + 3.0, rect.y + 3.0);
        game.update(&world);
        assert_eq!(game.ui.tooltip()[0].0, dir.display().to_string());
        let shown = game.text(ids::GUILD_MARKS_FOLDER);
        let end = shown.trim_start_matches('\u{2026}');
        assert!(dir.display().to_string().ends_with(end));
        // Forgotten with the game, the folder is not.
        game.window.reset(&mut game.ui);
        assert_eq!(game.window.folder.0, Some(dir.clone()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn what_happens_to_it_is_said() {
        let say = |event: &Event| guild_line(event, printable);
        let notice = |name: &str, notice| {
            let name = name.to_owned();
            say(&Event::GuildNotice { name, notice })
        };
        for value in 1..=17 {
            let notice_ = GuildNotice::from_wire(value);
            let line = notice("Bob", notice_);
            assert_eq!(line.is_none(), notice_ == GuildNotice::Ended, "{value}");
        }
        assert_eq!(
            notice("", GuildNotice::InGuild).as_deref(),
            Some("You are in a guild already.")
        );
        assert_eq!(
            notice("Bob", GuildNotice::InGuild).as_deref(),
            Some("Bob is in a guild already.")
        );
        let change = |change| {
            let name = "Bob".to_owned();
            say(&Event::GuildMember { name, change })
        };
        assert_eq!(change(GuildChange::Online), None);
        assert_eq!(
            change(GuildChange::Rank("Scouts".to_owned())).as_deref(),
            Some("Bob has the rank Scouts now.")
        );
        let ended = Event::GuildEnded {
            name: "Wolves".to_owned(),
            end: GuildEnd::Removed,
        };
        assert_eq!(
            say(&ended).as_deref(),
            Some("You were removed from the guild Wolves.")
        );
    }
}

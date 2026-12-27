<p align="center"><b>English</b> &nbsp; <a href="CHANGELOG.uk.md">Українська</a></p>

# What is new

## 2.4.1

Everything is compared with 2.4.0. This version adds nothing new: it makes what is there look right.

### Better

| Where | How it was in 2.4.0 | How it is now |
|---|---|---|
| Wi-Fi | *Properties* opened below a network, and everything under it moved | Every network has a page of its own, in the style of Files and Task Manager. Nothing opens inside the list and nothing moves |
| A panel that changes its height while it is open | For a moment it was seen twice, with moving words and a shadow | It changes in one frame |
| Other pages of the panels: Wi-Fi, *Sound*, *Reminders*, *Other cities*, *Timers* | The old page shone through the new one for a moment, or the panel was gone before the next one came | The next page is there at once and complete |
| *Sound*, Wi-Fi and Bluetooth | Their pages had different heights, so *Back* left the pointer | An open panel gets no lower, and *Back* stays where it is |
| A hidden taskbar | A program that you had closed could still stand on it for a moment when it came back | It knows which windows are open before it comes back |
| *Microphone* and *Volume mixer* | Could say for a moment that something was missing while it was still being read | Say so only when they know it |
| *All apps* in Start | Some icons came later than the names | The icons of the next page are ready before you open it |
| A copied picture opened from the list of <kbd>Win</kbd> <kbd>V</kbd> | Was blurred for a moment | Is sharp at once |
| The desktops, opened for the first time | Their pictures were black for a moment | The panel opens with the wallpaper in them |
| Wi-Fi that is turned off | The title of the list stayed there with the number of networks | Only the words that Wi-Fi is off |
| Bluetooth that is turned off | Devices were still listed as connected | Only the words that Bluetooth is off |
| *Connect* and *Disconnect* while they work | Looked as if you could press them again | Dim until the work is done |
| Pages of Files and Task Manager, the next file in quick look | The old page faded over the new one, so for a moment two texts lay one over the other | The new page is there at once and complete. Only the dark around a card comes and goes softly |
| Details in Files | After you closed a preview or cleared a search, the values and the picture of a video came later | They are there in the first picture |
| Folders under a drive in the sidebar | First came a line *Reading…*, then the folders, and everything below moved twice | The folders come at once |
| Gallery after **+** and **−** | New tiles came with an icon first, then with the picture | They come with the picture |
| A window of Files or Task Manager that comes back after it was minimized | For a moment it had holes where its buttons and its list belong, then came the old list or old numbers, and thumbnails faded in again | It is there at once and complete, with what is true now |
| The wave of a song in quick look | Took the place of the line with a jump | Grows out of the line |
| *Startup* in Task Manager | Services came one after another and moved the list | They come all together |
| *Back* from the page of a process | The number of the process and old values stayed above the list for a moment | The list is current at once |
| Dialogs, for example *Create archive* | The main button was dim at first, and a dialog that opened further jumped up | The button is ready at once, and the upper edge stays where it is |

### Not tested yet

- Connecting to a real Wi-Fi network and leaving it from its new page. The pages were checked with made-up networks.
- Everything that is listed below for 2.4.0.

## 2.4.0

Everything is compared with 2.3.0. The installer updates an installed new_win and keeps your settings.

### New on the taskbar

| New | How to use it |
|---|---|
| **Crop a screenshot,** and change what is drawn on it: move an arrow or a frame, give it another colour, write the words again, take it away | The pencil on the card of a screenshot, then *Crop* or *Move and change* |
| **The cover of what plays, and a line with the time.** Press any place of the line to go there | *Sound*, for players that tell Windows about them |
| **The time in up to three other cities** below the calendar | The globe in the calendar |
| **Memory in use and the speed of the network** beside the CPU and the GPU. Each one has its own switch, and a click opens its chart | *Taskbar settings*, *Resource widgets* |
| **The last minute of a widget** as a curve, and the three programs that take the most | Rest the mouse on the widget |

### New in Files

| New | How to use it |
|---|---|
| **Compare two files.** Two pictures lie one above the other, and you pull the line between them. Two texts show what was added and what is gone. For everything else you learn whether the files are the same | Choose two files and press <kbd>Space</kbd>, or *Compare* in their menu and in the details |
| **The player goes faster or slower,** from half the speed to twice as fast. Voices keep their pitch | The button with `1×`, or <kbd>[</kbd> and <kbd>]</kbd> |
| **Save a picture of a video,** as large as the video itself. It lies beside the video | The camera in the player, or <kbd>S</kbd>. <kbd>,</kbd> and <kbd>.</kbd> go one picture back or on |
| **Go to a tab by its number,** as in a browser | <kbd>Ctrl</kbd> <kbd>1</kbd> to <kbd>8</kbd>, <kbd>Ctrl</kbd> <kbd>9</kbd> for the last one |

### New in Task Manager

| New | How to use it |
|---|---|
| **What blue screens and failures can mean,** and what to do first | *System info*, *What this can mean* below the failures |

### Better

| Where | How it was in 2.3.0 | How it is now |
|---|---|---|
| The time in reminders, timers, the list of copies, Files and the charts of Task Manager | Always 24 hours | 12 or 24 hours, as the clock of Windows shows it |
| The icon of a program that Start finds for the first time | Its first letter stood there for a moment | Only the icon comes |
| A program that adds icons to the tray without end | All of them were kept | At most 200 of one program |
| A file with settings from a newer new_win | *Unsupported version* | The message says that new_win needs an update |
| The history in *Task Manager* that records only what the taskbar shows | CPU and GPU | Memory and the network too, when they are on |
| A narrow taskbar without room for all widgets | None of them was shown | Only the last ones leave |
| A button under the mouse in high contrast | Its words could be hard to read | They have the colour that Windows gives for it |
| The arrows in a text of the quick look | Moved a mark that could not be seen, so nothing happened for a while | Scroll at once, also after you pressed a button of the card |
| Markdown pages | A text cursor blinked on them | Nothing blinks |
| The length of a song or a video | The player and the details could differ by a second | Both say the same |
| Tables on Markdown pages | A short date could take two lines | Columns are as wide as their words |
| Files after a look at several PDF files | Could end with a failure when you closed the window | Ends as usual |
| The history of the computer and of programs | Was lost when the clock of the computer stood wrong for a while | Stays |
| *Startup*, *Hardware* and *Pinned folders* | Opened with the first line already chosen | Nothing is chosen until you choose |
| One folder open in two panes | Only one of them knew the size of the folders inside | Both show it |
| Percentages in Ukrainian | With a space on the taskbar, without it in Task Manager | With a space everywhere |

### Not tested yet

- The cover and the line with the time in a real player such as Spotify. They were checked with a made-up song.
- Cropping a screenshot, moving what is drawn on it and pulling the line between two pictures with a real mouse. The tests sent the same messages that a mouse sends.
- Everything that is listed below for 2.3.0, except for screenshots, which work.

## 2.3.0

Everything is compared with 2.2.1. The installer updates an installed new_win and keeps your settings.

### New on the taskbar

| New | How to use it |
|---|---|
| **Draw on a screenshot:** arrows, frames, a pencil, a marker, numbers, words, and a cover for what is private | The pencil on the card of a new screenshot, or *Draw on it* for a picture in the list of copies |
| **A picture stays above all windows.** Move it, resize it with the wheel, copy or save it | *Keep above all windows* on the same card or in the list of copies |
| **Any window stays above the others** | <kbd>Win</kbd> <kbd>Ctrl</kbd> <kbd>T</kbd>, or *Keep on top* in the menu of its button |
| **Any colour on the screen:** a magnifier shows the point, a click copies its colour | <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>C</kbd> |
| **Reminders:** once, every day, on weekdays or every week. A card comes at that minute and waits for you | *Reminders* in the calendar, or write it in Start |
| **Several timers** with names, a pause and more minutes | Press the timer on the taskbar |
| **The list of copies by kind,** and a page with the whole text, picture or list of files | The row under the search, then the eye on an entry or <kbd>Space</kbd> |
| **Paste it another way:** in one line, in the other keyboard layout, a link without tracking | The page of the entry |
| **Open a link on your phone** | The page of the link shows a code for the camera |
| **The volume of one program** | The wheel over its button |
| **Close windows with the mouse** in <kbd>Alt</kbd> <kbd>Tab</kbd> | The cross on a picture, or the middle button |
| **Any month or year at once** in the calendar | Press the name of the month |
| **The name of the keyboard layout** for a moment while the taskbar is hidden | Switch the layout |
| **All keys on one page** | *Taskbar settings*, *Keys* |

### New in Start

| New | How to use it |
|---|---|
| **Dates:** which day it will be, or how many days are left | `in 45 days`, `until 1 September` |
| **The time in other cities** | `time in Tokyo` |
| **Colours:** a sample and the other ways to write one | `#8a7cff`, `rgb(138, 124, 255)` |
| **Reminders** | `remind me tomorrow at 10 to call Ann` |
| **Timers with a name** | `timer 10 tea` |

### New in Files

| New | How to use it |
|---|---|
| **A map of a folder:** what takes the room. More room gives a larger rectangle, and the next folder grows out of the one you press | <kbd>Space</kbd> on a folder, or *What takes the room* in the details. A click goes deeper, <kbd>Backspace</kbd> goes back |
| **Markdown files as pages:** headings, lists, tables, code with colours, links | <kbd>Space</kbd> on a `.md` file. A button below shows the source |
| **The gallery shows what is inside:** a picture of a video, the first page of a PDF, the cover of a song. The first picture of a folder looks out of it | The *Gallery* view |
| **The album cover, the title and the artist** in the player and in the details | <kbd>Space</kbd> on a song |
| **A copy of a picture as JPEG, PNG or half the size,** for several files at once. The original stays, and the copy does not tell the place or the camera | *Save a copy* in the menu of the file |
| **The folders beside one in the address** | The arrow between the parts of the address |
| **Files go to a folder of the address** | Drag them onto its name |
| **The middle button of the mouse, as in a browser:** opens a folder in a tab behind, closes a tab | Press the wheel |
| **Duplicate a tab, close the others or those to the right** | The menu of the tab, or <kbd>F1</kbd> |
| **Open in new tab** from cards, pinned folders and drives | Their menu |
| **Signs of their own** on *Downloads*, *Pictures*, *Music* and the other known folders | Nothing to do |

### New in Task Manager

| New | How to use it |
|---|---|
| **Who was busy at that moment:** the programs that worked the most then | Point at a chart in *Performance*. The list on the right is there in a wide window |

### Better

| Where | How it was in 2.2.1 | How it is now |
|---|---|---|
| Opening windows and cards | Empty white or dark places were seen for a moment | The window appears complete |
| Quick look | The arrows and the rows of the details moved from file to file | They stay in place |
| Going to the next song in the player | The player disappeared for a moment and came back | All its parts stay in their places |
| The artist in FLAC files | Was written twice | Once |
| The address, the search and other fields | Answered only to the text itself | Answer over their whole height, and the part of the address under the mouse is lit |
| *Gallery* | Pictures ended a little below the upper line, the last row touched the bottom | They go right under the line, the last row has room below |
| Pictures that the *Gallery* reads while you scroll | Popped up | Come softly to their tile, and rise out of their folder |
| An empty folder in several panes | Only one pane said so | Each one says so |
| The window of all commands, <kbd>F1</kbd> | The first row was marked before you typed anything | Nothing is marked, and the field says what to type |
| Previews of windows, small notices and the names of buttons on the taskbar | Were there at once and gone at once | Come and go softly |
| A panel that gets higher or lower, for example the settings or the networks | Both pages were seen for a moment | One page turns into the other |
| Quick settings, *Sound* and the mixer | Each had a width of its own | One width, and they take each other's place |
| *Taskbar settings* | One long list | Groups with names |
| The day under the mouse in the calendar | Its highlight was larger than the circle of today | Both have the same size |
| <kbd>Win</kbd> <kbd>V</kbd> while the taskbar is hidden | The panel had two lower edges | It has one |
| The installer | Did not say what it replaces | Names both versions, and shows what is new at the end |

### Not tested yet

- A reminder that falls into the sleep of the computer, and a window of a program that runs as administrator above the others.
- The code of a link with the camera of a real phone. Another program read it correctly.
- <kbd>Win</kbd> <kbd>Ctrl</kbd> <kbd>T</kbd> and <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>C</kbd> pressed on a real keyboard, and marks pasted into another program.
- Files dragged with a real mouse onto a folder of the address, and text copied from a Markdown page.
- Everything that is listed below for 2.2.1.

## 2.2.1

Everything is compared with 2.1.0, there was no release 2.2.0. The installer updates an installed new_win and keeps your settings. Several of these ideas come from [smooth](https://github.com/fursonek/smooth), a taskbar for Windows. The code is written anew.

### New on the taskbar

| New | How to use it |
|---|---|
| **The list of what was copied:** texts, links, colours, files and pictures, with a search. A click pastes into the window you came from, so does <kbd>Enter</kbd> after a search or the arrows. A pin keeps an entry | <kbd>Win</kbd> <kbd>V</kbd> |
| **Large live pictures of all windows.** Type a part of a title, press a digit or close a window with <kbd>Delete</kbd> | <kbd>Alt</kbd> <kbd>Tab</kbd> |
| **A new screenshot waits above the taskbar** for a moment, also when the taskbar hides itself. Open it, save it, delete it or drag it into a chat | <kbd>Print Screen</kbd> or <kbd>Win</kbd> <kbd>Shift</kbd> <kbd>S</kbd>, then choose a part of the screen |
| **The volume in the style of new_win** instead of the sign of Windows | The volume keys, or the wheel over the speaker |
| **Pause, previous and next** above the button of a player | Point at the button |
| **Signs for a microphone or a camera in use,** with the name of the program | Point at the sign |
| **The taskbar hides only when a window needs its place** | *Taskbar settings*, *Hide taskbar*, *In the way* |
| **Each display shows its own windows** | *Taskbar settings*, *Window buttons* |
| **A window goes to another display** | Drag its preview there |
| **A light runs below a program that is starting** | Nothing to do |

The first three have a switch in *Taskbar settings*. When the taskbar of new_win is closed, the keys do what Windows does.

### New in Start

| New | How to use it |
|---|---|
| **Open windows are found** by a word of their title | Type the word |
| **An address opens the site** | `github.com` and <kbd>Enter</kbd> |
| **A timer** that counts down on the taskbar | `timer 10`, `timer 1:30` |
| **Remove a program** | Its menu, *Uninstall…* |


### Updates from the program itself

*Task Manager*, *Settings*, *Check for updates*. Only this button asks GitHub, nothing does so by itself. The installer is compared with the SHA-256 that GitHub names. If the new version does not start, the one before it comes back.

### Better in the whole program

| Where | How it was in 2.1.0 | How it is now |
|---|---|---|
| Side buttons of the mouse | Did nothing | Back and forward in Files, the quick look and Task Manager, and back in Start and the panels, as in a browser |
| Small charts of *Performance* | A box with the values covered the whole chart under the mouse | The values stand on the wide chart, a small one keeps its curve free |
| Glass of Files and Task Manager | Showed the wallpaper also above another program, with stripes in dark places | Shows what is really below, without stripes |
| Opening a window on a busy computer | Could wait for the picture of what is below | Opens at once, the picture comes under it afterwards |
| What lights up under the mouse | Touched the chosen value beside it, or was much wider than the button | Keeps its distance everywhere and is as wide as the button |
| Settings of Start, *Preview* | The buttons at the bottom jumped by a few pixels | They stay where they are |
| Notice after deleting in Files, with *Undo* | A large bright card in the middle of the list | A small reddish one in the lower right corner. Renaming and labels have the same with a colour of their own |
| Details of a file or a folder in Files | Opened with a few lines, then jumped to all of them | All lines have their place at once. A bar stands in for a value that is still being read. The size of a folder is there after *Back* too |
| Preview of a window above the taskbar | A thick frame in the accent color under the mouse | A thin grey line, the accent color is for the keyboard |
| Calendar | In a month of six weeks the days were lower, and the ring of the chosen day went over its highlight | The days have the same places in every month |
| An update by the installer | Gave up when another copy of the program ran on a hidden desktop of Windows, and left the taskbar closed | Such a copy is in nobody's way. If the installer has to give up, it names what is not finished and the taskbar returns |

### What happens to the things you copy

The list stays in memory and is gone after a restart. Only pinned texts, links, colours and files are written to the disk, encrypted for your Windows account. What a program marks as secret, as password managers do, never comes into the list. One button clears everything that is not pinned.

### Not tested yet

- A second display, a camera and the microphone of a real call.
- <kbd>Alt</kbd> <kbd>Tab</kbd> and <kbd>Win</kbd> <kbd>V</kbd> over a game in full screen. While a program runs as administrator in front, these keys do what Windows does.
- An update from a real release on GitHub. It was tried with test installers.

## 2.1.0

26 December 2026. Everything is compared with 2.0.0. The installer updates an installed new_win and keeps your settings.

[Files](#files) &nbsp; [Quick look](#quick-look) &nbsp; [Task Manager](#task-manager) &nbsp; [Taskbar and Start](#taskbar-and-start) &nbsp; [Motion](#motion) &nbsp; [Fixed](#fixed) &nbsp; [Less work for the computer](#less-work-for-the-computer) &nbsp; [Not tested yet](#not-tested-yet-2)

### Files

| New | How to use it |
|---|---|
| **All commands in one window.** Type a word or the keys of a command and start it, also with the wrong keyboard layout | <kbd>F1</kbd> or <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>P</kbd> |
| **Search inside files,** also Word, Excel, PowerPoint and EPUB. It says how many files could not be read | The filter button beside the search, *Search inside files* |
| **Search by several words and a pattern** | `report 2026 *.pdf` |
| **Only files with copies.** All copies but one can be selected at once | The same filter button, then *Select extra copies* in the menu of the empty space |
| **Copied text or a copied picture becomes a file** | <kbd>Ctrl</kbd> <kbd>V</kbd> in a folder |
| **Closed tabs come back.** In a new window the tabs of the last one | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>T</kbd> |
| **The address knows names, programs and `..`** | `Downloads`, `cmd`, `code .`, `C:/a/../b/` |
| **Copy or move to the other pane** | <kbd>Ctrl</kbd> <kbd>F5</kbd>, <kbd>Ctrl</kbd> <kbd>F6</kbd> |
| **Select what differs from the other pane** | The menu of the empty space, with two panes open |
| **Select all but these** | <kbd>Ctrl</kbd> <kbd>Shift</kbd> <kbd>A</kbd> |
| **Move the selected files to a new folder** | The menu of several files |
| **Redo** what was undone | <kbd>Ctrl</kbd> <kbd>Y</kbd> |
| **Where a file was downloaded from, and its SHA-256.** The warning of Windows about it can be removed | <kbd>Alt</kbd> <kbd>Enter</kbd>, *Checksum* and *Unblock* |
| **Every folder remembers its order and view,** together with the folders in it | Nothing to do |
| **The column *Created*,** and sorting by it | Right-click the names of the columns |
| **Compare a finished copy with its original,** both read from the disks themselves | *Transfers*, the button beside a finished copy |

Dates also say *Yesterday*. A copied folder keeps its date, also on another disk.

### Quick look

Press <kbd>Space</kbd> on a file.

| New | |
|---|---|
| **Documents** | The words of Word, Excel, PowerPoint, OpenDocument and EPUB files |
| **Archives** | The names and sizes of what is inside. A protected or damaged archive is called so |
| **Code with colours** | Rust, C, C#, JavaScript, Python, JSON, HTML, PowerShell and more |
| **WebP and SVG,** also as thumbnails | A WebP photo is turned the way the camera was held. Animated GIF and WebP move |
| **Delete and go on** | <kbd>Delete</kbd> sends the shown file to the Recycle Bin and shows the next one, <kbd>Ctrl</kbd> <kbd>Z</kbd> brings it back |
| **Video and music** | The volume stays for the next file. The pointer hides in full screen, and the screen stays on while a video plays |

### Task Manager

| New | How to use it |
|---|---|
| **The page *Windows settings*:** 13 switches in one place. They change only your account, and the same switch puts back what was there before | The menu on the left |
| **The list stands still** | Hold <kbd>Ctrl</kbd> |
| **Search by several words, a command, a publisher or a port** | <kbd>Ctrl</kbd> <kbd>F</kbd>, for example `:8080` |
| **Processes as a tree** | *Details*, *Select columns*, *Show as a tree* |
| **Find the process of a window** | Drag the aim beside the search to the window, or press it and choose from a list |
| **End several processes** after one question | Choose them with <kbd>Ctrl</kbd> or <kbd>Shift</kbd>, then <kbd>Delete</kbd> |
| **Scheduled tasks that start at sign-in** | *Startup* |

The 13 switches: dark apps, transparency, animation, mouse acceleration, Sticky Keys, Game Mode, background recording, file name extensions, hidden files, Explorer begins with This PC, tips and suggestions, advertising ID, personal offers.

### Taskbar and Start

| New | With the mouse | With the keyboard |
|---|---|---|
| **One more window of an app** | <kbd>Shift</kbd> and a click | <kbd>Win</kbd> <kbd>Shift</kbd> and a digit |
| **Its last window, then the next one** | <kbd>Ctrl</kbd> and a click | <kbd>Win</kbd> <kbd>Ctrl</kbd> and a digit |
| **The app as administrator** | <kbd>Ctrl</kbd> <kbd>Shift</kbd> and a click | <kbd>Win</kbd> <kbd>Ctrl</kbd> <kbd>Shift</kbd> and a digit |
| **The menu of the app** | Right-click | <kbd>Win</kbd> <kbd>Alt</kbd> and a digit |
| **Close a window from its preview** | The middle button | |

- An app that does not respond can be ended from the menu of its button. If it has come back to life in the meantime, it is left alone.
- Among similar apps, Start puts the one you open more often first.

### Motion

- Lists scroll smoothly instead of in jumps.
- Pages, menus, panels and Start appear and change softly.
- *Animation* on the page *Windows settings* turns all of it off, together with the animation of Windows.

### Fixed

| Where | What was wrong in 2.0.0 | Now |
|---|---|---|
| Safety | `new_win.exe` started from *Downloads* could load a library of the same name as one of Windows that lay beside it (17 names) | Libraries come only from the system folder |
| Shutdown with an open window | The size of the window and up to 5 minutes of history were lost | Both are saved, and the tabs too |
| Paths over 260 characters | The list did not refresh, programs had no name, <kbd>Ctrl</kbd> <kbd>Z</kbd> did not work | All of this works. The Recycle Bin does not take such paths, so Windows asks its usual question |
| Names with a dot or a space at the end | The file beside it, without the dot, could be copied instead | You are told that the file was not copied, and the other one is left alone |
| A damaged settings file | It was deleted | It stays beside the new one as `.damaged` |
| Colour labels | They could disappear until a restart when reading failed once | They are read again |
| System info | Two failures of the computer within 10 minutes had the same time | Each has its own |
| Quick look in full screen | It did not follow a change of the monitor, and a double click paused the video | It always fills the monitor, and a double click only opens full screen |
| Lists | A list could jump back after a click near its edge, and an empty row could appear in the middle | It stays where you scrolled to, and it is always drawn completely |
| Start | It opened with a white frame around the search | It opens without a mark, and the first letter goes to the search |
| Glass of the bar, Start and the panels | It showed the wallpaper even over a program | It shows what is really below |
| A folder that does not open | General advice about the disk | The real reason |

### Less work for the computer

Fewer cycles mean less work for the processor, less heat and more battery.

| | 2.0.0 | 2.1.0 |
|---|---:|---:|
| Task Manager at rest, *Performance* | 237 million cycles per second | **56 million** |
| Task Manager at rest, *Processes* | 65 million | **29 million** |
| Task Manager at rest, *Storage* | 109 million | **17 million** |
| Task Manager at rest, *Network* | 110 million | **18 million** |
| The taskbar at rest | 6.5 million | **1.3 million** |
| Task Manager, the first 3 seconds | 4.3 billion cycles | **0.9 billion** |
| Memory of Task Manager, *Processes* | 52 MB | **27 MB** |
| Memory of Files, a folder with 1,000 files | 42 MB | **20 MB** |
| Memory of Files, a folder with 200,000 files | 104 MB | **64 MB** |
| Open a window with 1,000 files | 317 ms | **157 ms** |
| Open a window with 50,000 files | 317 ms | **175 ms** |
| Open a window with 200,000 files | 317 ms | **270 ms** |
| One step of the wheel in a gallery | **188 million cycles** | 273 million |

The last row got worse: a smooth movement needs more pictures than a jump. A step in a list costs the same as before (27 million), and so do sorting and going into another folder.

Measured by the author on 26 December 2026, not by anyone independent: AMD Ryzen 7 9700X, 32 GB of memory, 2560 × 1440 at 240 Hz, Windows 11 LTSC 2024 (build 26100), both versions in turn on a desktop that is not shown. Times run until the picture of the window no longer changes, middle value of 6 openings. The other rows are from one run of each version. Your numbers will be different.


### Not tested yet

These things are built, but have not been checked under real conditions:

- The switches of *Windows settings* were tested on a separate branch of the registry and not on the real settings of Windows. The same switch puts everything back.
- <kbd>Win</kbd> and a digit together with <kbd>Shift</kbd>, <kbd>Ctrl</kbd> or <kbd>Alt</kbd>, and starting as administrator with the real question of Windows.
- After a copy that took longer than 10 seconds, the button of Files should flash on the bar.
- A second monitor with another scale, monitors with 60 Hz and graphics cards from NVIDIA.
- High contrast and Narrator of a real Windows.
- Disks with FAT32 and exFAT.
- An open window at midnight, when *Today* becomes *Yesterday*.
- A whole film in full screen, and a real shutdown with open windows. Only short videos and the messages of Windows for a shutdown were tried.
- Glass over many different programs, and the motion of the panels beside the bar. Both were looked at on a hidden desktop.

### Good to know

- Glass is drawn by new_win itself. Start and the panels take the picture below them when they open, so a video under them stands still. The bar renews it every 1 to 4 seconds and when windows change.
- Animated PNG files do not move. GIF and WebP with frames over 4 million pixels stay on the first frame.
- The quick look shows the first 64 KB of a text, and the names in an archive as far as the first 64 KB of its list go.
- If you go back to 2.0.0, it does not read the saved order and view of folders. Hide the column *Created* first, or 2.0.0 loses the widths of the columns too.

## 2.0.0

25 December 2026. The first release of the new program: [taskbar, Start, Files and Task Manager](https://github.com/ynujeqax/new_win/releases/tag/v2.0.0). It is a new program and not an update of NewWin 1.x, whose code stays in the branch [`v1`](https://github.com/ynujeqax/new_win/tree/v1).

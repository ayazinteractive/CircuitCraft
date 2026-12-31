# Your files

## A project is a folder

| In the folder | What it holds |
|---|---|
| `project.ccraft` | Name, rules, net classes, variants, analyses |
| `sheets/` | One file for each sheet |
| `parts/` | One file for each part you use |
| `board.json` | The board |

They are text files in JSON, so git shows what has changed. Copy, move or send the whole folder; it needs nothing else.
New projects are suggested in `Documents/CircuitCraft`.

`Cmd+S` saves. **Save project as…** goes on in another folder; **Save a copy…** writes one and stays where you are. Both
are under **More**, the three dots at the top right. A dot beside the name of the project means that there are changes
to save.

A project can be open in one window at a time. If another program has changed the files, for example git or an agent,
the next save tells you and does not write. Save again to replace those changes, or choose **Revert to saved** to take
them.

## Get work back

| What happened | What to do |
|---|---|
| A wrong step | `Cmd+Z`, as many times as you like since the project was opened |
| The program or the computer stopped | Start again. The program offers the unsaved work: press **Restore**. A copy is made every two minutes |
| You want what is on the disk | **Revert to saved**. What you had goes to **Earlier saves** |
| You saved something you regret | **Earlier saves…** keeps the last 20 saves of each project. Click one to open it; nothing on the disk changes until you save |

![Earlier saves of a project](images/earlier-saves.png)

These copies are on this computer only. They do not replace a backup or git.

Parts you are drawing in the workspace **Library** and have not saved are in the recovery copy too.

## Other files

| What | Where |
|---|---|
| Preferences, recovery copies, earlier saves, conversations with the assistant, logs | macOS: `~/Library/Application Support/CircuitCraft` · Windows: `%APPDATA%\CircuitCraft` · Linux: `~/.config/CircuitCraft` |
| Your own part libraries | `Documents/CircuitCraft/Libraries`, or the folder in the variable `CIRCUITCRAFT_LIBRARIES` |
| Manufacturing files | The folder you choose; the suggestion is `Documents/CircuitCraft/<name of the project>/fab` |

CircuitCraft sends nothing over the internet.

[Back to the guide](README.md)

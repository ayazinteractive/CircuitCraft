# AI agents

An AI agent can do in CircuitCraft what you can do: find parts, draw, check, simulate, place, route and export. There are
two ways, and they are independent of each other.

| | The assistant panel | An MCP client |
|---|---|---|
| Works on | The project that is open in the window; you watch | Its own copy in memory; it opens and saves files |
| Agent | A coding agent installed on your computer | Any program that speaks MCP |
| Limits | The permission you choose in the panel | The folders you allow, and the settings of your client |

Read what an agent made as you would read a colleague's work. It can be confident and wrong. The checks of the program
do not find a wrong pin or an unsuitable part.

## The assistant panel

> [!NOTE]
> This panel has been tested with a simulated agent, not yet with a real one.

1. Press `Cmd+J`. The panel lists the agents that are installed, and the command that installs each of the others. It
   knows Claude, Codex, Gemini and OpenCode.
2. Press **Connect** beside one. If it needs you to sign in, the panel says how.
3. Set **Permission**.
4. Write what you want, and press `Enter`. `Shift`+`Enter` starts a new line.

The plus sign attaches the selection, the findings of the checks, or a picture of the sheet or the board. A right-click on
a finding offers **Ask about this**. **Stop** ends an answer, and **Undo the changes of this answer** takes back what it
changed in the project.

### Permission

| Setting | What the agent may do by itself |
|---|---|
| **Ask first** | Read. It asks before every change |
| **Make edits** | Change the project and write new files. It asks before it overwrites or replaces something |
| **Do everything** | Everything, in the folder of the project |

![A request for permission](images/assistant.png)

A request shows the command as it will run, with its values. Read it before you press **Allow once**.

These settings rule the tools of CircuitCraft. Many agents have tools of their own for files and the terminal, and those
follow the settings of the agent, not these. The agent talks to its own service with your account; CircuitCraft itself
sends nothing.

## Any agent over MCP

The program `circuitcraft-cli` is an MCP server. It comes with the packages, beside the main program. On macOS it is
inside the app: `/Applications/CircuitCraft.app/Contents/MacOS/circuitcraft-cli`.

Most clients take this form in their settings. Use full paths:

```json
{
  "mcpServers": {
    "circuitcraft": {
      "command": "/full/path/to/circuitcraft-cli",
      "args": ["mcp", "--allow-path", "/full/path/to/your/projects"]
    }
  }
}
```

If a client asks for single fields: the type is *stdio*, the command is the path of the program, and the arguments are
`mcp`, `--allow-path` and your folder. Start the client again afterwards.

The agent can read and write only in the folder where its client starts the server and in the folders after
`--allow-path`, which you can give several times. A home folder or a whole disk never counts by itself. To replace a file
it has to say so in the command.

Try it with a sentence such as:

> Read the CircuitCraft guide "start". Then make a board with a 555 timer that blinks an LED once a second from 5 V, check
> it, and export it to `out/blinker`.

The server has eleven tools. Four short guides teach the agent the way from the schematic to the files. In the
conversation you see calls such as `check`, `look`, `simulate` and `autoroute`.

If you have the same project open in the window, save it first, and open it again when the agent has saved. The program
warns you if the files have changed under it.

## Commands without an agent

`circuitcraft-cli commands` lists every command, and `circuitcraft-cli commands board.place` shows the parameters of
one.

[Back to the guide](README.md)

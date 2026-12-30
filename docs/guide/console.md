# Read the session map

Press `N` to open Needs you. The longest wait appears first. Open a session
in its app to answer a question, or review an access request in the list.
The tray menu shows the same queue.

| On the map | What to check |
| --- | --- |
| Amber session | A question, plan or permission needs an answer. |
| Cyan session | The turn finished. Review the result. |
| Orange flicker | Look for a repeated command, consecutive tool failures or a pause mid-turn. |
| Red arc | Two sessions edited the same file within ten minutes. |

## Compare edits

Open the collision alert to see both diffs and their branches. Check whether
the changes touch the same lines. If they do, ask one session to pause or
[send the other a message](agents.md). A claim warns other sessions before
they edit a file. It leaves the file writable.

![Two diffs for the same file, with a branch above each one](../collision.png)

## Find a session

Press `Ctrl+K` to open the command palette. Type `?` followed by words from
the conversation to search transcripts. Select a result to read the session.

- Press `F2` to rename a session. XenoNet writes the title back to the app.
- In Desktop, press ``Ctrl+` `` to open a terminal in the session's folder.
- Use a handoff to open a fresh session with the goal, last request, stopping
  point and files the previous session touched.

[Check the projects folder](projects.md) if the repository is missing.
[Choose a theme](themes.md) to change the map's appearance.

<details>
<summary>Review activity and costs</summary>

Replay shows the last 24 hours in a minute. After ten minutes away, the
catch-up summary counts turns, tool calls, files and errors.

Open a session's statistics to see models, token use, tools and subagents.
Switch a chart to its table to read the values. API price estimates can differ
from your bill. Grok Build reports a cost only when it records one with an
API key. [How XenoNet estimates costs](how-it-works.md#where-the-data-comes-from)

</details>

[Animated preview](../showcase-preview.gif) · [Full demo](../showcase.mp4) · [Back to the guide](README.md)

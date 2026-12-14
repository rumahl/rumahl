# rumahl OS UX writing

Ordinary system dialogs describe the user's task and the app's effect. They do
not describe how an app is packaged or executed. A Linux app must speak the
same language as a native rumahl app.

## Rules

1. **Never mention Linux, containers, runtimes, X11, Wayland, streams or
   engines in ordinary system dialogs.**
2. **Always use the app's actual name** as shown in the launcher and titlebar
   (`Google Chrome`, not "the Linux app").
3. **Explain permissions and file access by their effect**, not by their
   implementation. Say what the app can do and what happens to the data.
4. **Keep technical details where they are relevant** — the app's page in
   Settings, the Store's provenance information, or Developer Mode. They do not
   belong in file pickers, launch screens, toasts or consent prompts.

## Examples

| Avoid | Use |
| --- | --- |
| Open a folder in the Linux app | Open folder |
| The Linux app can read and edit your selection. Changes sync with Files. | Google Chrome can view and edit files in the selected folder. Any changes will be saved automatically. |
| Grant read access | Choose files to view |
| Grant write access | Choose files to edit |
| Grant access | Use selected files |
| Container is starting… | App is starting… |
| The container is ready. The stream connection is being established. | The app is ready. Connecting to its window… |
| The runtime is ready. | The app is starting. |
| Files could not sync the selection with the Linux app. | The selection could not be shared with Google Chrome. |

## Shell-initiated sharing

When the user starts a share from the Files menu, the title names the action
(`Share folder`, `Share files`), while the description still names the app and
its effect:

> Share folder
> Google Chrome can view and edit files in the selected folder. Any changes will be saved automatically.

## App-initiated file picking

The picker title names the action the app requested (`Open folder`, `Open
file`, `Save file`). The description names the app and states that changes are
saved automatically. The confirm button repeats the action (`Open folder`,
`Open`, `Save`).

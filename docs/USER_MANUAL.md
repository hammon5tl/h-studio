# hStudio user manual

hStudio runs language models on your computer and makes them available to its
chat or to an external harness such as OpenCode or Pi. The inference engine is
included in the installed app; you supply the model files.

## Contents

- [First conversation](#first-conversation)
- [Navigating the app](#navigating-the-app)
- [Finding and managing models](#finding-and-managing-models)
- [Model settings and variants](#model-settings-and-variants)
- [Using the chat](#using-the-chat)
- [Tools, permissions and skills](#tools-permissions-and-skills)
- [Extensions: plugins and skills](#extensions-plugins-and-skills)
- [Context and token usage](#context-and-token-usage)
- [Connecting a harness](#connecting-a-harness)
- [Chat from another device](#chat-from-another-device)
- [Startup and closing the app](#startup-and-closing-the-app)
- [Performance and memory](#performance-and-memory)
- [Updates and data](#updates-and-data)
- [Troubleshooting](#troubleshooting)

## First conversation

1. Install and open hStudio. No separate text or image inference-engine installation is needed.
2. Open **Models**, search for a model and download a complete GGUF file suited
   to your computer. If you already have GGUF files, add their folder in **Models**.
3. The model is configured automatically. Its **Model settings** action in
   **Models** lets you customize inference and the name used by harnesses.
4. Click the provider status in the top bar to open **Provider control panel**,
   then choose **Start provider**.
5. Open **hChat**, select the model and send a message.

> **Installing on macOS:** Open the downloaded disk image and drag **hStudio**
to **Applications** in its window. Open the copy in Applications. On that first
launch, you can eject the installer disk and move the downloaded DMG to the
Trash. You can also keep it. In-app updates replace the installed app directly
and do not repeat this installation step.

> **When does a model load?** The first message loads the model. Starting the provider, selecting a model
or opening an existing chat does not load model weights. You can also use
**Load** in the control panel. The provider can keep several models ready;
when it needs room, it releases an idle model before loading another.
When a sent message wakes a model, the chat
shows **Loading model name**, then **model name ready**. The same status is
available for external hStudio providers that advertise model-loading support.
When reported by the provider, the loading line, status control and control panel
show a real percentage. Vision projectors and draft models have their own
counters and are named separately. A completed weight counter does not mark the
model ready until the engine confirms it.

### Attach files in hChat

Use **+**, drop a file anywhere in the conversation, or paste a photo. Each message accepts up
to six files totaling 10 MiB. With a model that supports image input, hChat sends
PNG, JPEG and WebP as visual input. Attachments are also available as files to
enabled tools on the hStudio computer, including for models without vision.
For example, an agent with a suitable image utility can resize a photo as a file.
Other binary formats, such as PDFs, may require tools that can read the format.

Attachments use the same compact card in the composer and conversation: the
filename, file type, size and a thumbnail when available. Click the card to
preview an image, PDF or text file. Other formats show their type instead.
Remove an unsent attachment with **×**. Sent and received attachments have a
download button; the preview also includes it. On the desktop, right-click an
attachment to reveal its original file in Finder or the system file manager.
Command-click on macOS or Control-click on Windows/Linux does the same.
An unsent file needs an original location supplied by the desktop file picker
or file drop for this action to be available.

Explicit links in a message can also open local files, folders or hStudio pages.
File links open a preview; folder links open the system file manager. File links
support the same right-click and Command/Control-click location shortcut as
attachments. Plain mentions and paths are not converted to links. Chat sharing
keeps references to the host's files and app controls as ordinary text.

To receive a file, ask the agent to attach it to its reply. Its attachments appear
after the response, above the date and copy controls. Your attachments appear
above your message. In Ask mode, review a file before the agent shares it with
the conversation. PDF previews render one page at a time and never run document
scripts or open embedded links.

### Generate and edit images

You can also ask a text model to generate an image without changing the chat's
selected model. In **Extensions → Skills**, open **Image generation** and choose
**Local** with an installed image model, or **Remote** with the image service's
full generation URL. Set an optional model ID or API key if the service requires
one, then save. Keep Skills enabled in **Settings → hChat → Tools**. Remote
requests also require Internet access and ask permission in Ask for approval.
For local generation, start the provider first. The result appears as a chat
attachment, and the text model can continue its response afterwards. If memory
is needed, hStudio releases an idle text model and reloads it for the next step.
Other running requests are preserved; wait for them to finish before trying again.
The skill generates from text; to edit an attached image, select an image-editing
model directly in the chat.

To work directly with an image model:

1. In **Models**, search for an image model and open its repository. Choose a
   model file and review the required components and memory estimate. If
   several verified component combinations are available, choose the required
   files. The whole package appears as one item in **Downloads**.
2. Start the provider, then open **hChat**, choose the downloaded image model
   and select an aspect ratio and resolution or use the model default.
3. Enter a prompt describing the image. For a model marked **Image editing**,
   attach a PNG or JPEG and describe the change. Send the prompt. The chat
   shows the percentage where the PNG will appear.
   Models that support a live preview show a rough image as generation progresses.
   The preview keeps the same size for a given aspect ratio when you change the
   output resolution, with a 256 px short side and a responsive fit on mobile.
   Use **Stop response** to cancel, or save the finished PNG from its attachment.

Set the default aspect ratio and resolution in the image model's settings under
**General**. Each variant can keep its own defaults. **Model default** in hChat
uses these saved settings; a size chosen for one chat or supplied by an API
request overrides them. Leaving the model's resolution on **Model default**
uses the image package's original dimensions.

Before the sampling percentage advances, the image engine may still be loading
the model, encoding the prompt or preparing GPU work. The preview shows the
reported phase without inventing a percentage for those preparation steps.
Weight loading shows its native percentage. If loading happens in several
parts, each part is named and has its own counter. Phases without a measurable
total show a loading indicator instead of a percentage.

The provider runs text and image inference on this computer, including requests
from Chat sharing. A submitted request loads its selected text model or starts its image job;
an already loaded text model can be reused.
Stopping the provider cancels active local generations and releases their models.
Image models are released after generation. Text models follow the idle timeout. If the local provider has a request in progress,
wait for it to finish before sending the image prompt. When more memory is
needed, hStudio can release an idle chat model before starting the image job.
Clients can use an image model API name with API access enabled with `POST /v1/images/generations`.
Open **Home → API access** for the endpoint, connection instructions and a sample request.

The download dialog lists the files and their total size. An incomplete
package shows which file or compatibility check is missing.

The **Default device** setting selects hardware for both engines. Each engine
uses a compatible backend on that device. **Memory protection** and the Vulkan
memory workaround also apply to both. **Text context**, **Text GPU layers**,
loaded-model capacity and idle timeout configure text inference.

## Navigating the app

The left navigation opens **Home**, **hChat**, **Models** and **Extensions**.
**Settings**, updates when available, and this manual are at the bottom.
Home has a sidebar with **Overview** and **API access**. Overview shows provider
status, resources and the **Runtime log**; API access contains harness connection
setup and instructions. API access is no longer a separate button in the main
navigation. Home remembers which of its two sections you last visited.

The top-bar sidebar button opens or closes the current page's sidebar. Clicking
the current page's navigation button does the same. Desktop
sidebars share a fixed width. Back and Forward follow pages, visited chats and
sidebar sections, including Home’s Overview and API access. Dialogs and inline
connection choices do not create history entries. Returning to a chat restores
its position without loading its model. Search text and filters remain when
returning to the Models page.

When the section sidebar is closed, hovering a main navigation button previews
that page’s sidebar beside the rail. It is slightly translucent and leaves a
small gap from the rail, with the same opening and closing motion as the full
sidebar. Moving between navigation buttons changes its contents without reopening
it. Hovering alone does not navigate, start setup or load a model. Click a preview
entry to open its page, section or conversation; the preview stays while the
pointer is on it or its navigation button, without forcing the full sidebar
open. Clicking a main navigation button to change pages also keeps its preview
open while hovered. A dialog opens over the preview; its
background covers the preview and ends its hover. Opening that page’s full sidebar replaces
the preview without replaying the opening animation. The preview uses a simpler
set of controls while retaining the sidebar’s row styles and spacing.

Use the search button beside **hChat**, **User manual** or **Settings** in its
sidebar to find chats, topics or settings. The button stays highlighted while
search is open. Press Escape or click the button again to close search and show
the full index. Selecting a manual topic or setting jumps to that section;
Back and Forward retain the position you left.
The Settings and manual indexes highlight the section you are reading as you
scroll, without adding entries to Back and Forward.

Desktop scrollbars appear while scrolling and fade after one second without
activity. Hovering a visible scrollbar keeps it visible and widens its thumb;
leaving it starts the one-second delay again. Dragging keeps it visible until
release. Popups and dialogs remain above background scrollbars.


Settings has a searchable index with **General**, **hChat** and **Provider**
groups. General contains app preferences, desktop startup, model downloads and
updates. hChat contains sharing, instructions, tools and web search. Provider
contains inference defaults and memory protection. Subsection navigation keeps
unsaved changes together until you save, cancel or leave Settings.

In **Settings → General**, choose the **Start page** shown when you open hStudio
(Home’s Overview by default) and the **Theme**: Auto follows the device's appearance,
or choose Light or Dark. **Home · API access** starts directly in Home’s API
access section. Appearance changes are previewed immediately; save to
keep them, or cancel to return to the saved settings. Shared chats follow an
explicit Light/Dark preference; Auto follows the remote device's appearance.

## Finding and managing models

### Find a model

**Models** combines files on this computer with public Hugging Face results and
custom model marketplaces. **All**, **Downloaded** and **Imported** filter the
view; imported files are scanned in place. Search updates as you type. Open a
result to compare its downloadable files. Quantizations are different encodings
of the same model: smaller files usually need less weight memory, with a possible
quality trade-off. File size alone does not tell you how much memory inference
will need.

The app inspects model headers to estimate weights, context cache and working
memory. An incomplete estimate means required information is unavailable, not
that the missing part costs no memory. Fit guidance does not predict response
quality or generation speed. Models also need support from the bundled engine.

Headers also identify auxiliary weights and incompatible quantizations. MTP
heads, DFlash/EAGLE3/DSpark helpers, projectors and adapters are not standalone chat
models. A complete model containing MTP weights remains a normal primary model.
Old repacked formats such as `Q4_0_8_8` are no longer supported: download `Q4_0`
or another supported quantization instead. Renaming a GGUF does not convert its
weights. A complete inspected tensor directory takes precedence over file-name
hints. Embedding and encoder models are valid files, but cannot be used for
generative chat models or speculative drafts.

### Manage downloads

**Include vision** is selected by default when the model download identifies a
matching projector. Compatible acceleration drafts are optional. You can add an
auxiliary later from the model’s download options without downloading its weights
again. The download dialog shows the extra disk space and reuses verified files.

Downloads can be paused and resumed in the same download entry. The app keeps
partial-download information across restarts; resume an unfinished item from its
entry in the **Downloads** panel in the top bar. The panel opens when a download
starts and also lists plugin/skill installation progress. An installed file is marked in Models and cannot be downloaded twice.
If you delete it, it can be downloaded again. Public gated repositories requiring
sign-in or acceptance are not supported by the built-in downloader.

Stopped entries have an X button on the right. Removing an unfinished model
download cleans up its partial and quarantined files first, with progress in the
same card. It discards the saved download progress. Completed model files and
installed plugins/skills remain installed when their history entry is removed.
If cleanup fails, the entry remains available to retry.

### Use existing files

To use files you already have, add their containing folder in **Models → Add → Model folder**. You can include another app's download folder, such as LM Studio's.
Discovery runs automatically at startup, when opening Models or returning to the
app, and periodically while browsing Models. It does not load a model or copy or
move its files. The settings button beside search manages **Model folders** and
**Marketplaces** in separate tabs. A complete split GGUF model appears as one
choice with its total size and file count. hStudio downloads and verifies every
shard in the same download entry before adding the model to your library. Pause
and resume apply to the whole set. Incomplete sets cannot be downloaded; if you
already have all their files, add the folder containing them.

### Inspect or remove a model

Click a downloaded model card to open its settings. Its final **Info** tab
contains the model metadata and file information. The three-dot menu and desktop
right-click menu offer **Model settings**, **Variants** and **Delete model**.
**Variants** lists the model’s saved variants and ends with **Create variant**.
Selecting a variant opens its settings; variants are not expanded inside model
cards. Click a card under **Discover models** to choose downloadable files.
Deletion permanently removes the model files and their saved configurations.
Removing an auxiliary file clears its association in other models’ settings while
preserving those models and their settings. Review the confirmation. An idle model is unloaded
before deletion; wait for any affected generation, loading or unloading to finish.
Unrelated models can keep working.
Removing a folder from scanning is the way to hide its models without deleting
their files.

### Organize marketplaces

In catalog settings, drag marketplace cards to change their order. From the
keyboard, focus a card, press Space, move with the arrow keys and press Enter;
Escape cancels. Results appear as each source responds and keep that source order while browsing and searching;
items within each source keep that source's relevance order. Disabled sources
are excluded from discovery without removing installed files. Catalog metadata
is checked automatically. Temporary failures retry in the background; a failed
check retains the previous results. These checks do not install or update items.


## Model settings and variants

Models become available after download or import. Their configuration is saved
by the provider, so it also works without the desktop open or before login.

| Task | Where to go |
| --- | --- |
| Customize context, sampling, devices or auxiliaries | **Models** → click the downloaded model card |
| Keep a second named configuration of the same weights | Model menu → **Variants → Create variant** |
| Edit an existing variant | Model menu → **Variants** → its display name |
| Inspect metadata and file information | Model settings → **Info** |
| Control whether a harness can use a model | **Model settings** → **API access** |
| Find connection instructions and manage network access | **Home → API access** |

### Edit a model or create a variant

Click a downloaded model card, choose **Model settings** from its menu, or use
the settings icon in hChat’s model selector. These open the same settings editor.
The dialog title includes the model name, and the header lists its known
capabilities, such as text generation, image input or image generation.

Use the model menu’s **Variants** submenu to open or create optional configurations.
Variants share the model files but have their own Model IDs and inference choices.
They are listed in that submenu rather than inside the model card. Deleting a
variant keeps the model and its other variants.

**Delete model** is at the lower left of the model settings dialog and opens a
permanent-deletion confirmation. It removes the model files and their saved
configurations; the corresponding button in variant settings deletes only that
variant, keeping the shared files.

Changing a name does not break existing chats: their model selection uses a
stable identifier. **API access** controls availability to harnesses; turning
it off leaves the model available in hChat. The switch is in the card at the top
of **General**. **Model ID** is directly above **Display name** in the same tab.
It is the exact identifier used in harness requests; changing it does not change
the app’s stable internal selection. Update a harness’s configuration if you
change the Model ID it requests.

Editing inference settings for an idle loaded model unloads it; it loads again
when a message uses it. Changes affecting an active generation or a model
loading/unloading remain disabled until it finishes. You can still edit display
names and manage unrelated models.

### Choose inference settings

Use **General** for context, **Reasoning**, **Sampling** and **GPU** for their
respective controls, and **Auxiliaries** for the separate Vision, Acceleration
and LoRA cards. The last tab, **Info**, is for metadata and file details.

- **Context:** the provider starts with **Auto**. The engine chooses an allocation
  based on available memory when loading; the actual value appears once the model
  is ready and can differ after a later load.
  New model settings use **Provider default**. Explicit token sizes remain available,
  capped at a known smaller model limit. **Model limit** uses
  that model's declared maximum. A larger context requires more memory; it does
  not automatically improve short answers.
- **Sampling:** **Model default** keeps available model defaults and engine
  fallbacks. Turn it off to customize values. Higher randomness is not always
  better; follow the publisher's recommendations when supplied.
- **Text GPU layers and device:** **Auto** is the default. Choose All, Auto or a custom layer maximum for text models and a
  device detected by the provider. **Auto** shows its recommended backend, such
  as **Auto — CUDA**. Only devices enumerated by the inference runtime are offered;
  an installed display adapter alone does not establish support. Profiles can
  keep Provider default; auxiliary models retain their runtime defaults. CPU only
  disables device offload. Detection never loads your models; packaged engines
  can check a tiny generated fixture in a separate process.
  See [GPU compatibility and backends](GPU_COMPATIBILITY.md).
- **Reasoning:** supported effort choices come from recognized model metadata
  and templates. An effort saved for the model is a fallback; a supporting harness
  can choose it for each request. Missing choices are not invented.
- **Vision:** **Auto** uses the installed projector recommended for the model.
  **Manual** lets you select a matching `mmproj` from any scanned model folder.
  **Off** disables image input for the model. hChat can still pass photos to
  tools as file attachments.
- **Acceleration:** choose **Auto** to use the installed recommendation, **Manual**
  to choose a draft file and method, or **Off**. Compatible methods include a
  smaller complete language model, MTP, DFlash, EAGLE3, and DSpark. Models with
  **Built-in MTP** can enable it with a switch and use their existing weights.
  Select **Use an external draft** to configure a separate file instead. Clients
  use the primary model's API name.
- **LoRA:** choose an adapter published for the base model and set its strength.
  The adapter changes the model’s responses.

**Memory estimate**, at the bottom of General, previews the model’s effective context, device, offload,
Flash Attention and auxiliary choices without loading its model. Expand it for
the known components and remaining limitations. Incomplete layouts or unknown
device allocations are not presented as a confirmed fit. Metal's recommended
working-set budget is guidance; it does not change your protection settings.

### Manage loaded models

The provider keeps up to two text models resident by default. **Settings → Provider
defaults → Maximum loaded models** changes this capacity. Memory availability
can require an idle model to be released sooner. When it needs room, the provider
releases an idle model; active work is allowed to finish. The configured capacity
does not guarantee that every combination fits. After inactivity, it unloads
model weights while leaving the provider online. **Settings → Provider defaults
→ Unload idle models** changes that timeout; **Never** disables it. Prompt
processing, reasoning and generation count as active work, even without visible
output.

Open **Provider control panel** from the provider status in the top bar. It shows
local models and variants, their state, allocated context, active requests and an approximate
idle-release countdown when available. Start or stop the provider there, or
load/unload an individual model. Unload is available only when that model is
idle. Stopping a provider with models loaded asks for confirmation and interrupts
current text or image generations. Simply opening or polling the panel does not load a model
or postpone its idle release.

### Automatic fitting

Native memory fitting is enabled when context, GPU layers, or both are **Auto**.
It can adjust only the automatic choices; fixed context sizes and layer counts
are preserved. If both are fixed, fitting is disabled. The model’s **Fit Off**
also disables it. A manual **Load** can retry once after confirmed memory
exhaustion, only when both settings are Auto and idle peers can be released.
This retry never repeats an inference request or a tool action. An allocation
that still cannot fit is reported as a load failure.

Provider defaults follow the same rules for models that inherit them. Memory
limits update without restarting the provider; settings that would immediately
stop it are rejected. Changing the local API port, provider executable or
process-wide GPU tweaks requires stopping an engine, but is allowed while the
provider has an empty catalog.

## Using the chat

The composer is available before a conversation exists. Send a first message
to create one. Model selection belongs to that conversation and can be changed
between turns.

Use **Create project** under **Projects** to choose a name, add one or more
folders and choose whether its chats share context. A project may also be used
without folders to organize conversations. Expand it to open its chats.
**Recents** contains every conversation, including chats inside projects;
opening either entry opens the same conversation. Both lists can be collapsed.

Open a chat's three-dot menu and use **Project** to add it to a project, move it
or remove its project assignment. On desktop, you can also drag a chat onto a
project. The project menu edits its name, folders and context sharing. Deleting
a project removes that local grouping and its folder permissions; it keeps the
chats and does not delete files. Remote chat can move conversations among
existing projects; create, edit or delete projects on the host computer.

Shared context lets a chat reference other conversations in the same project
when Read files is enabled in **Settings → Tools**. It supplies bounded recent
references and lets the model search older project messages when needed. It
does not merge transcripts or approval modes. Turning sharing off stops new
cross-chat references and searches, while preserving the chat's own visible
history. A project with several folders treats all of them as its workspace
for the selected approval mode.

The selector groups local models and their variants under the device’s name and saved connections
under **remote**. Variants display their display name without an appended Model ID.
**Download model** opens Models. **Add model** connects an
OpenAI-compatible server using its base URL, exact model ID and credentials if
required. When the server exposes metadata for that ID, hStudio imports supported
context and reasoning information. Only that model is added. Click a model's
name to select it, or choose a reasoning level when available. Hover over the
current selection to see provider, context and declared capabilities and to
change its reasoning level. Use the settings icon in a model row to edit its model settings
or its saved connection.

For minimal OpenAI-compatible catalogs, the app can also query LM Studio's or
Ollama's native read-only metadata for the same exact model. This does not load
weights. Named reasoning levels are shown only when explicitly advertised;
an on/off thinking capability alone does not establish Low/Medium/High levels.
The training context limit and the currently allocated context are different:
if the allocation is unavailable, set the external model's context explicitly.
For another hStudio provider, hChat refreshes the loaded allocation automatically.
A smaller manual client limit remains in effect.

Internal models need the provider running. External models work while the local
provider is stopped. Changing to an external model sends the conversation's
retained context and enabled tool definitions to that endpoint on the next turn.
Tools still run on the computer hosting this chat.

Assign a project from the conversation's menu to choose its working folders
for file edits and terminal commands. You can change that assignment between
turns. **Settings → Tools** controls available capabilities for all chats.
Set a global system prompt in **Settings → Instructions**;
leaving it empty sends no custom system prompt.

Responses render Markdown and highlighted code. Expand work, reasoning and tool
rows to inspect the steps and results. **Stop** interrupts the active turn;
interruptions and errors appear in its work flow. Use a conversation's three-dot
menu to rename, move or permanently delete it. On the desktop, right-click
opens the equivalent native OS menu. Catalog cards with a three-dot menu also
support native right-click actions. Delete chat has no undo.

Once the chat is idle, use the pencil below your latest message to edit it, or
the circular arrow to regenerate the response, for example after selecting
another model. The new answer replaces the previous one without an undo; if none
arrives, for example because the model cannot load, the previous answer stays in
the chat. Files attached to your message stay attached. Changes that tools made
to files are not reverted. Image generation chats keep every prompt and image,
so send a new prompt there instead.

The time below a response is followed by its generation speed in tokens per
second, when the provider reports it.

Links in replies have an icon, accent color and underline: a globe for a website,
a folder or file for a location on the host computer, and the relevant icon for
an hStudio page or object. In desktop hChat, click an app reference to open its
page or details, or a file reference to open a local file. Chat sharing keeps
host paths, app pages and other host references as plain text; web links and
the conversation's attachment previews and downloads work as usual. Opening a
conversation does not follow its links or read linked files.

You can jump directly to either end of a long conversation. Messages are drawn
near the visible area and may appear just after a fast jump; there is no need
to reveal older sections one at a time. Expanded work keeps its state when you
return to it. The button above the composer goes directly to the latest message
and keeps following new output; its arrow becomes a loading indicator while the
chat is working. Scroll up to read earlier messages. Returning to the bottom
resumes following the conversation.

Compatible hStudio models show **Loading X%** while processing the input for
the next inference. This input can include the conversation, instructions and
tool results, so loading can appear again during a task. The row disappears when
processing finishes and does not split grouped work steps. Models that do not
report this progress do not show a fabricated percentage.

## Tools, permissions and skills

File reading, writing, terminal and internet tools are enabled by default and
can be changed in **Settings → Tools** for all chats and models. Disabled tools stay unavailable in both permission
modes.

Use **All tools** to enable or disable the six tool groups together. Expand the
card to change individual groups. A centred switch with a dash means that only
some groups are enabled. Changing tools does not change the approval mode.

| Permission mode | Behavior |
| --- | --- |
| **Ask for approval** | Reads use your OS permissions. File changes inside the selected project are allowed; external file changes ask. Project terminal commands run without prompts only when confined by a supported sandbox. Broader commands ask. Every web query or page request asks. |
| **Full access** | Enabled tools can read, write, execute commands and access the internet without approval prompts, within the account's OS permissions. |

> **Permissions still apply.** Full access does not grant administrator privileges. Review the selected
project and mode before working with important files. An unavailable terminal
sandbox causes an approval request rather than silently removing confinement.

**Skills** are optional instructions for tasks such as debugging, research or
code review. hStudio discovers the project's `.agents/skills`, its own skills
folder and installed custom skills. Each skill uses a `SKILL.md` file. The app
adds the skill index first and loads a skill's instructions only when needed;
loading a skill does not grant extra permissions.

Web tools need internet access and use a search service separately from the
model. The default search service receives the search query; a custom SearXNG
HTTPS address can be set in **Settings → Web search**. A model's local inference endpoint alone
does not give an external harness web or file tools; that harness supplies them.

## Extensions: plugins and skills

### Connect a plugin

Open **Extensions → Plugins** to connect tools to hChat. Browse the enabled
marketplaces, search the official MCP Registry, or use Add for a custom local
process/HTTPS MCP endpoint.
Review local commands before saving them. **Save and check** performs the actual
connection and discovers its tools. Services requiring an account can use browser
sign-in when supported, or a bearer token/custom headers. Credential values stay
in private host storage and are omitted from connection summaries and discovery.

Reviewed `npx` recipes use a private Node.js runtime; package install scripts
are disabled. There are no built-in service suggestions outside your enabled
marketplaces.

### Find a plugin from a conversation

The agent searches every enabled plugin marketplace, including custom sources
and the MCP Registry, even when an installed connection already matches. Results
follow marketplace order and include source-specific paging. A failed source does
not hide results from the others. Empty searches and chats with Internet disabled
list matching installed connections without contacting marketplaces. Discovery
returns compact metadata; setup opens the same package review used in Extensions
and never installs or connects a plugin automatically. After explicit installation
and connection, the chat can continue with its ready tools or bundled skills.
The agent retrieves only the tool schemas it needs. In **Ask for approval**, integration calls ask for approval;
**Full access** can use already authorized connections without extra tool prompts.
New setup and account authorization always require your review. A task can wait
for setup and continue once the connection is ready.

### Install and manage packages

Choose **Skills** in the Extensions sidebar to see instruction packages. Both
catalogs separate **Installed** from **Discover plugins** or **Discover skills**.
**All** shows everything. **Public** includes installed and available public
packages; **Custom** includes manual connections, imports and custom sources.
Skills also has **System**, for skills included with hStudio. The sidebar provides
shortcuts to installed packages using their published names and icons. Use
**Add → Import skill** to review and import a folder containing `SKILL.md`; supporting
files are copied but never executed during import. **Settings → Tools** controls skill
and plugin use for all chats, with token estimates and links to their management
pages. Global tool preferences do not list individual skills. Skill bodies load on demand.

Open a plugin or skill card to read its details. The installed card's three-dot
menu offers **Enable/Disable** and **Uninstall**. System skills can be disabled
but are included with the app and cannot be uninstalled. Installed details also
have an **Enabled** switch beside the close button: turning it off keeps the installation and saved sign-in but
removes it from the agent's available tools or skills. A plugin containing several
connections and skills can be enabled or disabled as a package. Skill details show
their instructions; package display names, short descriptions and icons are used
when supplied by their publisher. Skill instructions appear in a smaller,
scrollable panel below the metadata. The same detail opens from the sidebar or
catalog. The chat workflow identifies skill and plugin operations by their names
and icons; this presentation does not add text to model requests.

Opening an included skill keeps the current page in place. Its detail dialog has
a back arrow to return to the parent plugin; the close button closes the detail.

### Set up a connection

Plugin details show each MCP connection in its own card. Enabled connections are
checked automatically while their details are open; the checks pause when the
window is hidden and leave an active tool call alone. Open a connection's details
to sign in or enable it when needed. Checks never execute tools or begin account
authorization.
Click the connection card to open its details, then use the header's back arrow
to return to the plugin. Public catalog connections show their icon, description,
status and tools; custom connections open their configuration editor. Public
connections also offer **Credentials** for a bearer token or the package's declared
environment variables and headers. Leave a field blank to keep its saved value,
or select the clear/remove option to erase it. Saving checks an enabled connection
without changing its server or command. A disabled connection remains disabled.
The card itself has no settings button.

Plugin details list their MCP connections, included skills and any declared app
dependencies. Registered app references that require ChatGPT services are
identified separately; they do not become a working connection in hStudio.

Searching Models, Plugins or Skills includes all their enabled catalog sources
and installed items, regardless of the selected tab. Tabs return when you clear
the search, keeping their previous selection.

Connections belong to the computer hosting the chat, including before-login
mode. Remote browser chats can use existing integrations; setup, credentials and
skill imports are managed in the desktop app. External harnesses connected to
hStudio's model API configure their own integrations.

### Add a marketplace

Use **Add → Marketplace** to add another source. The marketplace manager checks sources automatically and lets you
reorder, disable or remove them while retaining installed content. Only
supported marketplace formats are accepted; see [marketplace formats](MARKETPLACES.md).
Public catalog entries are not a guarantee of compatibility: inspect package
requirements before installing. OpenAI public skill/plugin sources are supported
where their packages are portable, alongside the MCP Registry.
The catalog settings button also opens marketplace management. Uninstall removes
the package’s owned components and credentials, preserving independently replaced
or shared skill files.

### Create a skill or plugin

Use **Add → Create Skill** or **Add → Create Plugin** in the respective catalog to
open a fresh hChat draft with a creation request ready to edit. The message is
not sent automatically and does not start a model.

The bundled system skills are **Create skill**, **Create plugin**, **Install skill**, **Review agent**, **Image generation**, and **hStudio Docs**. Documentation is included with this app
version and works offline. Review agent guides the selected model.

## Context and token usage

Context is the working space available to a model request. Instructions,
conversation, tool results, reasoning and the generated response share it.
The composer ring shows current context use; hover it, or tap it on touch
devices, for details. Counts may be estimated before a request or when an
external provider does not support exact counting.

**Settings → Tools** estimates how much instructions, tools and skills add to a
request. Enabling or inspecting them does not load a model. Reported token
usage measures requests actually processed; a conversation's cumulative usage
can exceed its context size because the same retained input can be sent in
several requests. Cached input is included in input, not added again.

### Automatic compaction

When a known context budget fills, hStudio automatically summarizes earlier
working context and continues the task. Compaction can occur before a request
or while the agent is working. It takes an additional model request and may
take a few minutes. The full transcript remains visible; the summary replaces
working input, not saved history. If the provider's context size is unknown,
set it for the external model so hStudio can budget and compact it correctly.

A response can also reach its own output limit while context space remains.
hStudio keeps the partial response and tries to continue it up to twice;
reaching that output limit alone does not trigger compaction. Internal models
and verified hStudio connections use the actual context allocated after loading.
If that allocation cannot be read, hStudio reports the problem rather than
assuming a context size. Unfinished tool calls are never executed.

## Connecting a harness

Open **Home → API access** to manage harness connections to your models.
This section does not share the chat interface. Choose where the harness runs and follow the numbered setup
and **Use these settings on the client** instructions.

| Connection | Use |
| --- | --- |
| **This computer** | A harness on this computer. The default URL is `http://127.0.0.1:8082/v1`; use `local` if the harness requires an API key. |
| **Same network** | A harness on a trusted private LAN. Enable LAN access, use the displayed host address and port, then create a named API key. HTTP is not encrypted. |
| **Anywhere** | A harness elsewhere. Connect both devices to Tailscale, use the host's SSH service and run the generated tunnel command on the client. Traffic is encrypted; no router forwarding or public domain is needed. |

For LAN, copy an API key when creating or rotating it; it is not shown again.
Private IPv6 ULA addresses are supported as well as private IPv4. IPv6 URLs use
brackets, for example `http://[fd12:3456::10]:8083/v1`. The app selects an assigned
private interface; it does not open HTTP on public IPv6, a wildcard interface or
a link-local address requiring a scope identifier.
Delete a key to revoke it. The SSH route authenticates through SSH and needs
no additional hStudio key. hStudio reuses an existing SSH service at the current
Tailscale address; each client opens its own forwarding session. Follow the
host-key verification instructions before accepting a first connection.

If no SSH service is available, the setup action uses built-in **Tailscale SSH**
on Linux and macOS with the system Tailscale daemon. Its access is limited to
Tailscale and controlled by the tailnet's SSH rules. On Windows, setup uses
OpenSSH with an app-created firewall rule limited to Tailscale. An existing
user-managed SSH server or firewall configuration is preserved; if it also
allows LAN access, hStudio does not silently remove that access.

The host address, SSH username and server port can be edited before SSH setup.
Use the existing server's port if it differs from 22. The client tunnel port and
optional private-key path belong to the generated client command.

Keep the SSH terminal open while the harness uses the tunnel. The displayed
loopback address is on the client computer. A host restart can end the tunnel;
run its command again. Tailscale and the host's SSH policy/firewall must allow
the client. hStudio does not reset existing tailnet policy. When using Tailscale
SSH, that policy must permit the selected account and forwarding. An existing
OpenSSH server must permit forwarding in its own configuration.

Client instructions include fields to copy for compatible harnesses and JSON
exports where supported. Use a model’s API name as the model ID, not
the GGUF filename. A credential-only provider connection may still need the
model configuration imported in the harness.

## Chat from another device

Use **hChat → Chat sharing** for a browser on a phone, tablet or another
computer. This shares the host's conversations and tools. It is independent
of API access and needs no SSH tunnel.

1. Open **Settings → hChat → Chat sharing**, enable sharing, then choose
   **Connection details**. Its single setting enables LAN and Tailscale routes.
2. Choose **LAN** for the same trusted network, or **Remote · Tailscale** for
   another network.
3. For Tailscale, use its explicit setup action if necessary. Install and sign
   in to Tailscale on the other device too. Status checks and setup continuation
   are automatic; opening the modal does not start installation or login.
4. Create a pairing code. Scan the QR code or open the displayed URL on the
   other device, then complete pairing.

### Manage paired devices

Pairing codes expire after five minutes and work once. LAN and Tailscale have
separate paired-device lists. Revoke a device in its route's list to remove
access. The browser remembers a successful pairing for up to 90 days.

> **Pair trusted devices only.** A paired device can use the host's chat, models and tools, including approval
responses. The browser can move chats among projects already on the host;
project names, folders, context sharing and deletion are managed on the desktop. File and
terminal actions still execute on the host under the selected permission mode.

LAN chat uses HTTP on a trusted private network. Tailscale carries remote chat
inside its encrypted network. Do not forward the chat port on your router.
Turn sharing off in **Settings → Chat sharing**. Closing the browser does not
cancel an active task; reconnect to see its progress.

## Startup and closing the app

**Settings → Desktop startup** controls how the provider becomes available:

- **Open the app at login:** opens the desktop app after you sign in.
- **Start in the system tray:** starts that login app without its main window.
- **Start provider with app:** starts the provider whenever you open hStudio.
- **Keep running when the window closes:** closing the window leaves the app
  in the tray. This is off by default. **Quit hStudio** exits it.
- **Provider before login:** installs a native system service so the provider
  and configured sharing can work before desktop login. It is off by default.

Stop the provider before changing before-login mode. That switch applies
immediately and asks for OS authorization when installation/removal requires
it. While enabled, the other startup choices are on and locked. Turning it off
removes the system integration, restores your prior choices and retains models,
conversations and settings. Ordinary Start/Stop does not reinstall the service
or ask for administrator approval.

Before-login remote access also requires Tailscale and SSH to be available then;
use the dependency setup offered by the app. Encrypted disks still need their
normal boot unlock, and model files must be accessible to the background provider.
Detected startup limitations appear under the before-login switch. See
[startup and resource access](STARTUP_ACCESS.md) for the OS-specific cases.
**Stop provider** cancels local text and image inference while keeping chat and its controls
available. External-model conversations can continue. With **Provider before
login**, the system service also keeps chat available after the desktop app is
closed. Turning off Chat sharing closes sharing. Disabling before-login mode,
uninstalling its service or installing an app update stops that service owner.
Without before-login mode, quitting the desktop app closes its chat sharing.

Other settings remain drafts until **Save changes**. **Cancel** discards them.
Leaving Settings with unsaved changes asks whether to save or discard.

## Performance and memory

**Home → Overview** shows CPU/GPU activity, generation speed and memory. Dedicated-GPU systems
have separate GPU VRAM and RAM bars. Unified-memory systems show one shared
pool. Sensor availability depends on the OS and graphics driver; a dash means
there is no usable reading. Where supported, the power-reading eye button
offers one-time OS authorization.

Where process-level readings are available, resource bars separate hStudio and
its model processes from the remaining System usage. Hover the legend for the
measurement scope. GPU activity and dedicated VRAM show only total usage when
the driver provides no reliable per-process reading; missing readings are not
presented as zero.


Memory requirements include model weights, context cache and working buffers.
Larger context and additional draft/vision models can increase requirements.
A model's disk size is not its runtime allocation.

### Memory protection

Choose a profile in **Settings → Memory protection**, then Save changes:

| Profile | When to use it |
| --- | --- |
| **Balanced** | Balance model capacity with room for other work |
| **Strict** | Leave more free memory when loading a model |
| **Relaxed** | Load models with a smaller free-memory margin |
| **Custom** | Set RAM and VRAM load limits and reserves, or use Auto for individual values |
| **Off** | Disable hStudio's load budgets and recovery after allocation errors |

The preset budgets are calculated from this computer's detected memory and shown
in the card. Only Custom exposes editable reserves and limits. Its values remain
saved when switching to another profile. A reserve leaves memory free for other
work. A limit sets the load budget. The VRAM budget accounts for the graphics
card's total usage, including other apps. The RAM budget covers the provider
and its models. On a unified-memory device, CPU and GPU share one budget.

Each load uses current memory availability. Auto leaves space for working
buffers and adjusts context and GPU layers where those settings use Auto. If
another model needs the space, hStudio can unload idle models or wait for busy
models to finish.

A model already generating can finish when available memory dips below the
reserve. If the runtime reports an allocation failure, the request shows an
error. With protection enabled, hStudio unloads idle models and waits for other
requests to finish before unloading their models. The provider stays online.
You can send another message to retry. If the problem repeats, use a lighter
model, reduce context, or close other applications using memory.

For exact preset formulas and Custom's Auto values, see
[Memory protection details](PROFILES.md#memory-protection).

### Optional GPU acceleration

The installed app is ready with CPU/Vulkan on Windows/Linux or Metal on macOS.
On the first Metal startup, the driver compiles shader libraries before reporting
its devices. hStudio allows up to 90 seconds for that check. A separate tiny
generated fixture verifies the packaged engine's selected GPU; detection does
not open your models or send a request to your provider.
When another applicable backend is missing, a setup offer can appear at launch
and below **Default device** in **Settings → Provider defaults**. Choose the setup
action to obtain only the component needed for the detected hardware. Progress
and verification appear in the same area; no global SDK installation is needed.
Existing usable drivers and runtime libraries remain in place.

**Ignore** closes the launch offer. **Don't ask again** prevents future launch
offers while leaving manual setup available in Settings. Setup does not start
just because the app or Settings is opened. Existing inference continues while
a component is prepared; use it after the next provider start. A failed or
cancelled setup leaves the previous working runtime available.

If generation is slow, check the runtime log in Home → Overview for CPU fallback and loading errors.
macOS uses Metal. Windows/Linux select from prepared, available backends: compatible
CUDA on NVIDIA, Vulkan as the conservative AMD default, and usable SYCL on Windows
Intel devices or Vulkan on Linux Intel devices. HIP/ROCm is a fallback only when
Vulkan cannot be used and its installed runtime and exact GPU target are supported. Auto falls back to CPU when no usable GPU is
enumerated. A recommendation is not a performance benchmark. The app does not
install GPU drivers; a smaller model or context can help when the working set
exceeds available fast memory.

Hardware-specific tweaks appear only for relevant configurations. The **Vulkan
memory workaround** defaults to **Auto**, using each device's native memory
layout. **On** forces it; **Off** restores the ordinary allocation path and
requires a compatible hStudio module. A small **Auto recommended** tag identifies
manual overrides. Unified-memory devices use their separate native path. Larger
CUDA launch queues remain an optional manual multi-GPU prompt-processing tweak.
These controls take effect when the provider starts, so stop it before changing
them. See [runtime policy](RUNTIME_POLICY.md) for source-build requirements.

## Updates and data

Installed builds check for newer stable releases. An update button appears
above Settings when one is available for the package. Download it, then choose
**Restart and install**. The app verifies its signature and preserves model
files, conversations and preferences. Source/development launches do not offer
app updates. Update checks use the app's published release channel.

Back up model files and the app's data together when moving computers. Model
folders can be outside the app-data folder, so copying preferences alone does
not copy models. Keep credentials private. Deleting a chat or model in hStudio
does not erase copies held by an external backup system.

## Troubleshooting

| Problem | Check |
| --- | --- |
| No internal models in the chat or harness | Check the model folder and its saved model settings; enable API access for harnesses. Refresh or import the harness's generated model configuration. |
| Model loads only when sending | Expected: selection and chat opening do not load models. |
| Model unloads while provider stays online | Check the idle timeout, new model loads and allocation errors in the runtime log in Home → Overview. Active reasoning and generation count as work. |
| Model fails to load or runs out of memory | Read the affected model’s error in the runtime log in Home → Overview or in the chat. Use a lighter model, reduce context or close other applications using memory before retrying. |
| Provider before login cannot start; controls wait for its connection | Open Settings → Desktop startup and use **Repair setup** in the startup warning. Confirm OS authorization if requested. A healthy stopped provider does not require repair. |
| Port already in use | Close the previous app/provider or choose an unused port in Home → API access. Do not start two providers against the same port. |
| Tool-call tags appear as text | The model/template may not support structured tool calls. Read the saved compatibility error and use a compatible model. |
| Context or reasoning choices are missing | The model/server may not publish enough metadata. Set an external context manually; unsupported reasoning choices are not guessed. |
| Remote URL is unreachable | Check both devices are online, on the selected network/tailnet, and use the current displayed address. Check firewall/tailnet policy. A local status check cannot prove reachability from the client. |
| Tailscale was replaced or changed mode | Connect the currently intended Tailscale daemon, then use its current address. Old device addresses and browser origins can require a new tunnel or pairing. |
| Remote chat stops after quitting | Keep the desktop app running/in the tray, or configure Provider before login and its network dependencies. |

For a bug report, include the app version, OS, GPU/driver, steps to reproduce
and the relevant runtime-log error. Remove API keys, pairing links, private prompts
and file contents from diagnostics before sharing them.

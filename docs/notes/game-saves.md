# Game saves

How the title reaches its saves (`XGameSave`) and how hle keeps them.

## {1BFFF3AF-F14A-40A3-8E35-9ADA906593F9} is game saves (XGameSave)

The title asks for it with the provider `{704C3F58-E629-4CC2-B197-30511B996FE2}`, which the PC
runtime's PDB names as the service GUID of `SGameSaveImpl`
(`GameRuntimeService<…SGameSaveImpl…>::GetServiceGuid` loads it). Its table (`GameSaveImpl::vftable`,
for the chained interfaces `IGameSaveImpl4/3/2/1`): after the three IUnknown methods,
3 XGameSaveInitializeProvider, 4 XGameSaveInitializeProviderAsync, 5 XGameSaveInitializeProviderResult,
6 XGameSaveCloseProvider, 7 XGameSaveGetRemainingQuota, 8 XGameSaveGetRemainingQuotaAsync,
9 XGameSaveGetRemainingQuotaResult, 10 XGameSaveDeleteContainer, 11 XGameSaveDeleteContainerAsync,
12 XGameSaveDeleteContainerResult, 13 XGameSaveGetContainerInfo, 14 XGameSaveEnumerateContainerInfo,
15 XGameSaveEnumerateContainerInfoByName, 16 XGameSaveCreateContainer, 17 XGameSaveCloseContainer,
18 XGameSaveEnumerateBlobInfo, 19 XGameSaveEnumerateBlobInfoByName, 20 XGameSaveReadBlobData,
21 XGameSaveReadBlobDataAsync, 22 XGameSaveReadBlobDataResult, 23 XGameSaveCreateUpdate,
24 XGameSaveCloseUpdate, 25 XGameSaveSubmitBlobWrite, 26 XGameSaveSubmitBlobDelete,
27 XGameSaveSubmitUpdate, 28 XGameSaveSubmitUpdateAsync, 29 XGameSaveSubmitUpdateResult,
30 XGameSaveFilesGetFolderWithUiAsync, 31 XGameSaveFilesGetFolderWithUiResult,
32 XGameSaveFilesGetRemainingQuota; the `PFXGameSave…` functions follow, from 33.

Source: observed — `local/tools/guidsym.py` on both GUIDs (the title's shim at +0x55df210 loads
them) and `local/tools/vtables.py` on `GameSaveImpl::vftable`, in the PDB of the public PC runtime.
Used by: `tempo_hle::xgameruntime` (the table), `tempo_hle::xgameruntime::gamesave`.

## The title opens its saves with its title ID as the configuration ID, without sync on demand

`HRESULT XGameSaveInitializeProviderAsync(XUserHandle requestingUser, const char* configurationId,
bool syncOnDemand, XAsyncBlock* async)` "must be called successfully before other XGameSave APIs
are used"; `XGameSaveInitializeProviderResult(async, provider)` gives the provider's handle, and
`void XGameSaveCloseProvider(provider)` frees what it holds.

The title calls it at +0x28d3ed2 with the user's handle, a configuration ID kept in a global it
fills at run time (+0x79f7830, in `.data` past the file's bytes) and `syncOnDemand` false. In our
run the ID was `00000000-0000-0000-0000-00007952987a`: zeros and the title ID `XGameGetXboxTitleId`
gives (7952987A). On failure it sets its state to 3.

`hle` keeps a provider's saves in a host folder for the configuration ID and the user, which
outlives the run: `%LOCALAPPDATA%\tempo\<the title's folder name>\GameSave\<configuration ID>\<user
ID>`, made by the initialization's work. Nothing is ever synced: the saves are local, offline.

Source: observed — the title disassembled at +0x28d3e80..+0x28d3f04 and hle's log of the call in a
`tempo run`. Public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesaveinitializeproviderasync,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesaveinitializeproviderresult,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavecloseprovider.
Used by: `tempo_hle::xgameruntime::gamesave`.

## A container is a named folder of blobs; a missing one gives no callback

`HRESULT XGameSaveGetContainerInfo(XGameSaveProviderHandle provider, const char* containerName,
void* context, XGameSaveContainerInfoCallback* callback)` "will return only one result if found",
calling `bool callback(const XGameSaveContainerInfo* info, void* context)`.
`XGameSaveContainerInfo` is `{ const char* name; const char* displayName; uint32_t blobCount;
uint64_t totalSize; time_t lastModifiedTime; bool needsSync; }`; `needsSync` is "only ever true if
you called XGameSaveInitializeProviderAsync with syncOnDemand set to true". A container "is
equivalent to a folder in a file storage system", populated with blobs. Container names: up to 256
characters; a path of letters, digits, `_` and `/` up to the last `/`; a file name of letters,
digits, `_`, `.` and `-`, not empty, not ending with `.`, without `..`; an invalid name gives
`E_GS_INVALID_CONTAINER_NAME` (0x80830001). The error codes `XGameSave.h` defines (0x80830001 to
0x80830012) have none for a container that does not exist.

The title (+0x28d2e50) clears a byte of its own (`[rsi+0x2ac]`, which its callback sets), calls
`XGameSaveGetContainerInfo` with the name it keeps at `[rsi+0x438]`, and when the byte is still
clear and its state is 0xf, moves its state to 0x10; it returns whether the HRESULT is a success.
A missing container is a success with no callback.

`hle` keeps a container in a folder named after it with each `/` as `%` (a character names cannot
hold): its blobs are the files in its `blobs` folder, its display name the file `display name`.
Its size is the blobs' sizes summed, its time the latest of theirs and their folder's.

Source: observed — the title disassembled at +0x28d2e50..+0x28d2eb6. Public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavegetcontainerinfo,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavecontainerinfocallback,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/structs/xgamesavecontainerinfo,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavecreatecontainer,
`XGameSave.h` (PC GDK).
Used by: `tempo_hle::xgameruntime::gamesave::{XGameSaveGetContainerInfo, valid_container_name}`.

## Enumerating containers calls back once for each, until the callback returns false

`HRESULT XGameSaveEnumerateContainerInfo(XGameSaveProviderHandle provider, void* context,
XGameSaveContainerInfoCallback* callback)` runs the callback "for every container" of the
provider; the callback returns false to stop the enumeration. The title calls it (slot 14) once
it has picked its user, after A on the first screen.

`hle` gives the containers in the order of their names, each read as `XGameSaveGetContainerInfo`
reads it (the order is our choice; the documentation gives none). A folder in the provider's
folder whose name is not a container's (with `%` back as `/`) panics.

Source: public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesaveenumeratecontainerinfo.
Observed — its trap in `tempo run` on the title, called from +0x55df693, after A was pressed on the
first screen.
Used by: `tempo_hle::xgameruntime::gamesave::XGameSaveEnumerateContainerInfo`.

## An update writes a container's blobs all at once; a container exists once one is submitted

The write path, as the documentation gives it: `XGameSaveCreateContainer(provider, name,
&container)`, `XGameSaveCreateUpdate(container, displayName, &update)`, then
`XGameSaveSubmitBlobWrite(update, blobName, data, byteCount)` and
`XGameSaveSubmitBlobDelete(update, blobName)` gather what the update does, and
`XGameSaveSubmitUpdate(update)` or `XGameSaveSubmitUpdateAsync(update, async)` with
`XGameSaveSubmitUpdateResult(async)` carries it out, "the whole operation to succeed or fail
atomically"; `XGameSaveCloseUpdate` and `XGameSaveCloseContainer` free the handles. From the PC
GDK's `XGameSave.h`: a blob name holds at most `GS_MAX_BLOB_NAME_SIZE` (65) bytes with its NUL, a
blob and an update at most `GS_MAX_BLOB_SIZE` (16 MiB), `E_GS_UPDATE_TOO_BIG` is 0x80830005.

After the first-run screens (both boxes of the terms ticked, then "Confirmar") the title writes two
containers, each with the display name its name, through the asynchronous submission: `Player`
(blobs `Save Game Header`, 296 bytes, and `Save Game Data`, 2012) and `SettingsProfileSettings`
(`Save Game Header`, 296, and `Save Game Data`, 7344).

`hle` makes nothing on the host when a container is opened: the container is made when an update
of it is submitted (the documentation does not say when one starts to exist). A submission copies
the container's blobs into a folder beside the provider's (`<user ID>.update\<container>`), writes
the display name and the update's blobs there, removes the container's folder and moves the copy
into its place; a failure partway panics. A blob is a file named after it: names of letters,
digits, spaces, `_`, `.` and `-`, neither starting nor ending with a space nor ending with `.`
(Windows drops those from file names); any other panics. `XGameSaveSubmitBlobDelete` is not
implemented: the title has not called it.

Source: public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavecreatecontainer,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesaveclosecontainer,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavecreateupdate,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavecloseupdate,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavesubmitblobwrite,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavesubmitupdate,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavesubmitupdateasync,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavesubmitupdateresult,
`XGameSave.h` (PC GDK). Observed — the traps of `XGameSaveCreateContainer` and of the first blob
name in `tempo run`s past the first-run screens, and `hle`'s log of the writes.
Used by: `tempo_hle::xgameruntime::gamesave::{XGameSaveCreateContainer, XGameSaveCloseContainer,
XGameSaveCreateUpdate, XGameSaveCloseUpdate, XGameSaveSubmitBlobWrite, XGameSaveSubmitUpdate,
XGameSaveSubmitUpdateAsync, XGameSaveSubmitUpdateResult}`.

## Reading gives the blobs asked for, laid out in the title's buffer after their headers

`XGameSaveReadBlobData(container, blobNames, &countOfBlobs, blobsSize, blobData)` and
`XGameSaveReadBlobDataAsync(container, blobNames, countOfBlobs, async)` with
`XGameSaveReadBlobDataResult(async, blobsSize, blobData, &countOfBlobs)` read the named blobs (the
names are optional: the asynchronous call's remarks say its result gives "the count of blobs in
the container"); the result fills an array of `XGameSaveBlob` (`{ XGameSaveBlobInfo info; uint8_t*
data; }`, `XGameSaveBlobInfo` being `{ const char* name; uint32_t size; }`) in the title's buffer,
whose size the title takes from the call's result size. `E_GS_PROVIDED_BUFFER_TOO_SMALL` is
0x80830007, `E_GS_BLOB_NOT_FOUND` 0x80830008. `XGameSaveEnumerateBlobInfoByName(container, prefix,
context, callback)` calls `bool callback(const XGameSaveBlobInfo* info, void* context)` for every
blob whose name starts with the prefix, until it returns false.

With its saves on the host the title reads both containers at start (asynchronously, `Player`
whole and `SettingsProfileSettings` first by its header, then whole), and after A on the first
screen enumerates its containers, then for each enumerates the blobs named `Save Game Header` and
reads that one synchronously. It then skips the first-run screens and loads the story.

`hle` reads all of a container's blobs in the order of their names when no names are given, and
the named ones in their order otherwise; a name the container lacks gives `E_GS_BLOB_NOT_FOUND`.
A result is the `XGameSaveBlob`s, then each blob's name and data, the pointers into the title's
buffer; its size is what that takes. The enumeration gives the blobs in the order of their names.

Source: public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavereadblobdata,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavereadblobdataasync,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesavereadblobdataresult,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesaveenumerateblobinfobyname,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgamesave/functions/xgamesaveblobinfocallback,
`XGameSave.h` (PC GDK, the structures). Observed — the traps of the three functions and `hle`'s log of
the reads in `tempo run`s with the saves on the host.
Used by: `tempo_hle::xgameruntime::gamesave::{XGameSaveReadBlobData, XGameSaveReadBlobDataAsync,
XGameSaveReadBlobDataResult, XGameSaveEnumerateBlobInfoByName}`.

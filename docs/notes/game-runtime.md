# The game runtime

## The title loads xgameruntime.dll itself and reaches it through two exported functions

After looking for `G:\xgameruntime.dll` (`GetFileAttributesW`), the title calls
`LoadLibrary("xgameruntime.dll")`, then, through `GetProcAddress`:
`InitializeApiImplEx2(0x633600002712, 0x65F400001EDD, 2, 0)` and, on success (a zero HRESULT),
`QueryApiImpl(&guid, &guid, &object, 0)` for each API family it uses: the same GUID twice, the
object written to the third argument. The title's `.rdata` also holds the names `InitializeApiImpl`,
`InitializeApiImplEx`, `UninitializeApiImpl` and `XErrorReport`, all exported by the public PC
runtime.

Source: observed — `tempo run` on the title with hle's probes of these functions logging their
arguments; the exports of `windows/bin/x64/xgameruntime.dll` in the public PC GDK (10.0.26100).
Used by: `tempo_hle::xgameruntime`, `tempo_loader::process` (modules hle stands in for).

## An interface GUID names an immutable method table

A COM interface has a unique IID and, once published, no part of its definition may change. So the
method table the public PC runtime gives for a GUID is the one the title expects for it.

Source: public — https://learn.microsoft.com/en-us/windows/win32/com/interface-design-rules
("They must be immutable. Once they are created and published, no part of their definition may
change.")
Used by: `tempo_hle::xgameruntime` (method tables from the PC runtime).

## {073B7DCB-1FCF-4030-94BE-E3C9EB623428} is the async API: XAsync, XTaskQueue and XThread

Its table: 0 QueryInterface, 1 AddRef, 2 Release, 3 XAsyncGetStatus, 4 XAsyncGetResultSize,
5 XAsyncCancel, 6 XAsyncRun, 7 XAsyncBegin, 8 (deprecated XAsyncBeginAlloc), 9 XAsyncSchedule,
10 XAsyncComplete, 11 XAsyncGetResult, 12 XTaskQueueCreate, 13 XTaskQueueCreateComposite,
14 XTaskQueueGetPort, 15 XTaskQueueDuplicateHandle, 16 XTaskQueueDispatch, 17 XTaskQueueCloseHandle,
18 XTaskQueueSubmitCallback, 19 XTaskQueueSubmitDelayedCallback, 20 XTaskQueueRegisterWaiter,
21 XTaskQueueUnregisterWaiter, 22 XTaskQueueTerminate, 23 XTaskQueueRegisterMonitor,
24 XTaskQueueUnregisterMonitor, 25 XTaskQueueGetCurrentProcessTaskQueue,
26 XTaskQueueSetCurrentProcessTaskQueue, 27 XThreadSetTimeSensitive,
28 XThreadVerifyNotTimeSensitive, 29 XThreadAssertNotTimeSensitive, 30 XThreadIsTimeSensitive.
Each method takes the object first, then the public function's parameters.

Source: observed — `local/runtime-probe/probe.py`: loads the public PC runtime, calls its
`QueryApiImpl` with this GUID twice, and names each entry of the returned object's table with
dbghelp and the PDB the GDK ships next to the DLL (`AsyncAPI::<method>`); no method is called.
Used by: `tempo_hle::xgameruntime`.

## XThreadAssertNotTimeSensitive breaks into a debugger if the thread is time sensitive

It takes nothing and returns nothing; with no debugger attached it does nothing.

Source: public — https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xthread/functions/xthreadassertnottimesensitive
Used by: `tempo_hle::xgameruntime::async_api`.

## QueryApiImpl's first argument names a provider; for most interfaces it is not the interface

The title asked for `{BF2346B2-39AF-4658-B5EA-44713C7E83B3}` with the provider
`{37E56907-2F10-41E8-B72F-36EDB185331A}` and a fourth argument of 0x7FFE5000; for the async and
user interfaces the provider was the interface itself and the fourth argument 0. The public PC
runtime answers that pair after `InitializeApiImplEx2` (before it, `QueryApiImpl` fails with
0x89240100).

Source: observed — `tempo run` on the title (hle's log of each query); `local/runtime-probe/probe.py`
with the same arguments.
Used by: `tempo_hle::xgameruntime::QueryApiImpl`.

## {BF2346B2-39AF-4658-B5EA-44713C7E83B3} is networking (XNetworking)

Its table after the three IUnknown methods: 3 XNetworkingQueryPreferredLocalUdpMultiplayerPort,
4 …PortAsync, 5 …PortAsyncResult, 6 XNetworkingRegisterPreferredLocalUdpMultiplayerPortChanged,
7 XNetworkingUnregisterPreferredLocalUdpMultiplayerPortChanged,
8 XNetworkingQuerySecurityInformationForUrlAsync, 9 …AsyncResultSize, 10 …AsyncResult,
11 XNetworkingQuerySecurityInformationForUrlUtf16Async, 12 …AsyncResultSize, 13 …AsyncResult,
14 XNetworkingVerifyServerCertificate, 15 XNetworkingGetConnectivityHint,
16 XNetworkingRegisterConnectivityHintChanged, 17 XNetworkingUnregisterConnectivityHintChanged,
18 XNetworkingQueryConfigurationSetting, 19 XNetworkingSetConfigurationSetting,
20 XNetworkingQueryStatistics (`MultiplayerNetworkingImpl::<method>`).

Source: observed — `local/runtime-probe/probe.py`, as for the async API.
Used by: `tempo_hle::xgameruntime`.

## {01ACD177-91F9-4763-A38E-CCBB55CE32E0} is users (XUser)

Its table after the three IUnknown methods, `UsersImpl::<method>`: 3 XUserDuplicateHandle,
4 XUserCloseHandle, 5 XUserCompare, 6 XUserGetMaxUsers, 7 XUserAddAsync, 8 XUserAddResult,
9 XUserGetLocalId, 10 XUserFindUserByLocalId, 11 XUserGetId, 12 XUserFindUserById,
13 XUserGetIsGuest, 14 XUserGetState, 15 XUserGetGamertag, 16 XUserGetGamerPictureAsync,
17 XUserGetGamerPictureResultSize, 18 XUserGetGamerPictureResult, 19 XUserGetAgeGroup,
20 XUserCheckPrivilege, 21 XUserResolvePrivilegeWithUiAsync, 23 XUserGetTokenAndSignatureAsync,
24 …ResultSize, 25 …Result, 26 XUserGetTokenAndSignatureUtf16Async, 27 …ResultSize, 28 …Result,
29 XUserResolveIssueWithUiAsync, 31 XUserResolveIssueWithUiUtf16Async,
33 XUserRegisterForChangeEvent, 34 XUserUnregisterForChangeEvent, 35 XUserGetSignOutDeferral,
36 XUserCloseSignOutDeferralHandle, 37 XUserAddByIdWithUiAsync, 38 XUserAddByIdWithUiResult,
39 XUserGetMsaTokenSilentlyAsync, 40 …Result, 41 …ResultSize, 42 XUserIsStoreUser,
43 XUserPlatformRemoteConnectSetEventHandlers, 44 XUserPlatformRemoteConnectCancelPrompt,
45 XUserPlatformSpopPromptSetEventHandlers, 46 XUserPlatformSpopPromptComplete,
47 XUserIsSignOutPresent, 48 XUserSignOutAsync, 49 XUserSignOutResult. Slots 22, 30 and 32 hold one
shared function the PDB names `GameUIImpl::XGameUiShowSendGameInviteResult` (identical functions
folded into one); after `…WithUiAsync` and `…WithUiUtf16Async` they are taken to be
`XUserResolvePrivilegeWithUiResult`, `XUserResolveIssueWithUiResult` and
`XUserResolveIssueWithUiUtf16Result`, the public API's matching result functions (an inference).

Source: observed — `local/runtime-probe/probe.py`, as for the async API.
Used by: `tempo_hle::xgameruntime`.

## The title adds the default user silently; hle's device has one offline user, PLAYER

The title's first user call is `XUserAddAsync` through its runtime shim at +0x55de140, called from
+0x1dbc5c5 with options 0x1, `AddDefaultUserSilently`: "Gets the user who launched the game
without popping up any UI". `XUserAddResult(async, newUser)` then gives the user's handle, or
`E_GAMEUSER_NO_DEFAULT_USER` when there is no default user. The title then asks the handle's
`XUserGetId` (the user's XUID), `XUserGetLocalId` (an `XUserLocalId`, one `uint64_t` that
"uniquely identifies a user within a gaming session"), and duplicates the handle
(`XUserDuplicateHandle`). A duplicate keeps the local ID; `XUserCompare` returns 0 for two handles
of the same user; `XUserCloseHandle` is called once for each handle.

`hle` has one user, signed in on the device with no Xbox network account: the name on the
reference first screen's prompt ("PLAYER") is its gamertag, its XUID and its local ID are 1. Its
handle is the same for every duplicate and stays valid for the whole run, so a close frees
nothing; a handle that is not the user's panics.

Source: observed — hle's log of `XUserAddAsync` (options 0x1) and the traps of `tempo run`
on the title (`UsersImpl::XUserGetId` called from +0x55dd09f, `XUserGetLocalId` from +0x55dd117,
`XUserDuplicateHandle` from +0x55dcb8b); the reference first screen (`local/reference/boot/`).
Public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xuseraddasync,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xuseraddresult,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/enums/xuseraddoptions,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xusergetid,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xusergetlocalid,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/structs/xuserlocalid,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xuserduplicatehandle,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xuserclosehandle,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xusercompare.
Used by: `tempo_hle::xgameruntime::users`.

## {CEF4FAC0-7676-4A94-A119-4C43F9EB5B74} is a second users table, with only XUserGetGamertag

The title asks for it with the users' provider `{01ACD177-91F9-4763-A38E-CCBB55CE32E0}` (its shim at
+0x55de420 loads both GUIDs) and calls slot 3 with five arguments. The PC runtime's PDB lists the
GUID among the users class's interfaces (`ImplementsHelper<…IUsersImpl7…>::FillArrayWithIid`
references it), and the live table `QueryApiImpl` gives for it is a `UsersImpl::vftable` whose
slot 3 is `UsersImpl::XUserGetGamertag`, after the three IUnknown methods.

`HRESULT XUserGetGamertag(XUserHandle user, XUserGamertagComponent gamertagComponent, size_t
gamertagSize, char* gamertag, size_t* gamertagUsed)`: the components are `Classic` 0, `Modern` 1,
`ModernSuffix` 2 and `UniqueModern` 3; a modern gamertag that is not set "is identical to"
the classic one, and the suffix is empty if there is none. A buffer too small gives
`E_INSUFFICIENT_BUFFER`, an unknown component `E_INVALIDARG`.

The title then asks `XUserGetIsGuest`, `XUserGetState` (`SignedIn` 0, `SigningOut` 1, `SignedOut`
2), `XUserGetAgeGroup` (`Unknown` 0, `Child` 1, `Teen` 2, `Adult` 3), and `XUserCheckPrivilege(user,
options, privilege, hasPrivilege, reason)` with options 0 for privileges 185, 188, 189, 190, 196,
198 and more (`CrossPlay`, `Clubs`, `Sessions`, `Broadcast`, `ManageProfilePrivacy`, `GameDvr`…).

`hle`'s user has a classic gamertag only (PLAYER), is no guest, is signed in, is an adult (the
title is for adults; another age group would bring parental limits) and has every privilege: that
the network is offline, the connectivity hint says (above).

Source: observed — the title disassembled at +0x55de420..+0x55de49a, the GUIDs it loads read from
the file, `local/tools/guidsym.py` and `local/runtime-probe/probe.py` (slot 3) on the public PC
runtime, the traps and hle's log of a `tempo run` of the title. Public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xusergetgamertag,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/enums/xusergamertagcomponent,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xusergetisguest,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/enums/xuserstate,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xusergetagegroup,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/enums/xuseragegroup,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/functions/xusercheckprivilege,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/enums/xuserprivilege,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xuser/enums/xuserprivilegedenyreason.
Used by: `tempo_hle::xgameruntime::users`.

## {0B9D556E-AB70-43F4-BAA0-9999AC4CB040} is packages (XPackage)

The title asks for it with the provider `{AF406016-E850-4AA8-A88D-2F3DCB9DAC7E}` and a fourth
argument of 0xFFFFFFFF00000000. Its table after the three IUnknown methods (`PackageAPI::<method>`):
3 XPackageGetCurrentProcessPackageIdentifier, 4 XPackageIsPackagedProcess,
5 XPackageCreateInstallationMonitor, 6 XPackageCloseInstallationMonitorHandle,
7 XPackageGetInstallationProgress, 8 XPackageUpdateInstallationMonitor,
9 XPackageRegisterInstallationProgressChanged, 10 XPackageUnregisterInstallationProgressChanged,
11 XPackageGetUserLocale, 12 XPackageFindChunkAvailability, 13 XPackageEnumerateChunkAvailability,
14 XPackageChangeChunkInstallOrder, 15 XPackageInstallChunks, 16 XPackageInstallChunksAsync,
17 XPackageInstallChunksResult, 18 XPackageEstimateDownloadSize, 19 XPackageUninstallChunks,
20 (see below), 21 XPackageRegisterPackageInstalled,
22 XPackageUnregisterPackageInstalled, 23 XPackageMount, 24 XPackageGetMountPathSize,
25 XPackageGetMountPath, 26 XPackageCloseMountHandle, 27 XPackageGetIdentifier, 30
XPackageGetWriteStats, 31 XPackageEnumerateFeatures, 32 XPackageUninstallUWPInstance,
34 XPackageUninstallPackage, 37 XPackageMountWithUiAsync, 38 XPackageMountWithUiResult,
41 XPackageGetPackageKind. The PDB names slots 20, 28, 35 and 39 XPackageEnumeratePackages (20, 28
and 35 are one function, 39 another), 29, 36 and 40 XPackageRegisterPackageInstalled and 33
XPackageEnumerateFeatures too: other versions, or identical functions folded into one. Slot 42 is
the class's destructor: the table has 42 methods. The title calls slot 39 as
`XPackageEnumeratePackages(kind, scope, context, callback)`: two 32-bit values, then two pointers
(title +0x2937bf0 passes 1, 0, a context and a function; its runtime shim calls table entry +0x138).

Source: observed — `local/runtime-probe/probe.py` with this GUID, provider and fourth argument, as
for the async API; the title's call disassembled.
Used by: `tempo_hle::xgameruntime`.

## The title's package is installed completely, with no downloadable content

The title asks for its package's identifier (`XPackageGetCurrentProcessPackageIdentifier(33,
buffer)`), creates an installation monitor of the whole package with it (no chunk selectors, a
5000 ms interval, a task queue), registers a progress callback on it, then enumerates content
packages (`XPackageKind::Content` 1, `XPackageEnumerationScope::ThisOnly` 0). The identifier is an
opaque string of at most 32 characters (`XPACKAGE_IDENTIFIER_MAX_LENGTH` 33 with its terminator)
that names the installation to the other package functions. A monitor reports progress through
`XPackageInstallationProgress { u64 totalBytes, installedBytes, launchBytes; bool launchable,
completed; }` and calls its callbacks when progress changes; an installed package does not change.
Enumeration calls the callback once per package found.

Source: public — `XPackage.h` (PC GDK);
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/functions/xpackagegetcurrentprocesspackageidentifier,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/functions/xpackagecreateinstallationmonitor,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/structs/xpackageinstallationprogress,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/functions/xpackageregisterinstallationprogresschanged,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/functions/xpackageenumeratepackages,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/enums/xpackagekind,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/enums/xpackageenumerationscope;
observed — `tempo run` (hle's log of the arguments) and the title's call at +0x1ce6e87.

Used by: `tempo_hle::xgameruntime::package`.

## The title runs from its installed package: XPackageIsPackagedProcess is true

`bool XPackageIsPackagedProcess()` tells whether the process has an installation identity. The
title's folder is the contents of a package: `appxmanifest.xml`, `MicrosoftGame.Config`, a chunk
layout (`layout_<guid>_xs.xml`) and `Update.alignmentchunk` sit next to its executable.

Source: public — https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xpackage/functions/xpackageispackagedprocess;
observed — the title's folder listing.
Used by: `tempo_hle::xgameruntime::package`.

## {41A4E10C-5A7E-41D9-8C37-37BDE62A07D6} is persistent local storage (XPersistentLocalStorage)

The title asks for it with the provider `{F4FAF4D4-2D04-4FCE-B3E0-474A713A3E84}`, which the PC
runtime's PDB names as the service GUID of `SPersistentLocalStorageImpl`
(`GameRuntimeService<…SPersistentLocalStorageImpl…>::GetServiceGuid` loads it). Without a
persistent local storage entry in a game config the PC runtime does not give the object
(`QueryApiImpl` fails), so the table is read from the image: `PersistentLocalStorageAPI::vftable`,
one table for the chained interfaces `IPersistentLocalStorageImpl3/2/1`. After the three IUnknown
methods: 3 XPersistentLocalStorageGetPathSize, 4 XPersistentLocalStorageGetPath,
5 XPersistentLocalStorageGetSpaceInfo, 6 XPersistentLocalStoragePromptUserForSpaceAsync,
7 a function shared with other tables (`GameUIImpl::XGameUiShowSendGameInviteResult`, identical
functions folded), after `…Async` taken to be `XPersistentLocalStoragePromptUserForSpaceResult` (an
inference, as for users), 8 XPersistentLocalStorageMountForPackage; slot 9 is the destructor.

Source: observed — `local/runtime-probe/probe.py` with this GUID and provider (QueryApiImpl fails),
then the PDB of the public PC runtime: the symbol at the provider GUID's only code reference and the
entries of `PersistentLocalStorageAPI::vftable` (dbghelp, the DLL mapped without running it).
Used by: `tempo_hle::xgameruntime`.

## {35F07670-706E-4BFB-9476-090798C5EBF3} is the display (XDisplay)

The title asks for it with the provider `{03F0FE74-FDD9-4E5C-B630-F9339C47ACC5}`. Its table
(`DisplayModeImpl::<method>`): after the three IUnknown methods, 3 and 4 are two functions the PDB
both names `XDisplayTryEnableHdrMode` (one per chained interface, `IDisplayModeImpl1` and `2`);
slot 5 is the destructor. The title calls slot 4 as `XDisplayTryEnableHdrMode(preference, info*)`:
a 32-bit value, then a pointer (its runtime shim at +0x55dcdfc).

`XDisplayHdrModeResult XDisplayTryEnableHdrMode(XDisplayHdrModePreference, XDisplayHdrModeInfo*)`:
Unknown 0 (failure), Enabled 1, Disabled 2; preference PreferHdr 0, PreferRefreshRate 1. The info
(three floats of tone map luminance) is given when HDR is enabled; otherwise the game initializes in
SDR.

Source: observed — `local/runtime-probe/probe.py` with this GUID and provider; the title's call
disassembled. Public — `XDisplay.h` (PC GDK);
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xdisplay/functions/xdisplaytryenablehdrmode,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xdisplay/structs/xdisplayhdrmodeinfo
Used by: `tempo_hle::xgameruntime::display`.

## {8836FE87-EDB9-4FE3-8DAD-05F0D2CD5B40} is feature availability; every feature is available

Its table: 0 QueryInterface, 1 AddRef, 2 Release, 3 XGameRuntimeIsFeatureAvailable
(`bool XGameRuntimeIsFeatureAvailable(XGameRuntimeFeature feature)`, "true if the Gaming Runtime
feature is available"). `XGameRuntimeFeature` numbers 22 features, `XAccessibility` 0 to
`XGameStreaming` 21. The PC runtime, initialized as the title initializes it, answers true for all
22. The title asks it while it loads the story, at the start of its 3D rendering.

hle answers true for each of the 22, as the runtime does; a feature it then lacks traps where it
is used. A value past them panics.

Source: public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgameruntimefeature/functions/xgameruntimeisfeatureavailable,
`XGameRuntimeFeature.h` (PC GDK). Observed — `local/runtime-probe/probe.py` with this GUID (the
table, named as for the async API); `local/runtime-probe/feature.py`, which calls slot 3 of the PC
runtime's object for each value; the trap of slot 3 in `tempo run` on the title.
Used by: `tempo_hle::xgameruntime::feature`.

## {BBFBDCC7-BFE7-409B-A5CA-EDF054960B4D} is game events; offline each is dropped

Its table: 0 QueryInterface, 1 AddRef, 2 Release, 3 XGameEventWrite (`HRESULT
XGameEventWrite(XUserHandle user, const char* serviceConfigId, const char* playSessionId, const
char* eventName, const char* dimensionsJson, const char* measurementsJson)`). The PC runtime's
`QueryApiImpl` refuses this GUID (0x89245108), but its PDB names it: `GetServiceGuid` of the
`GameRuntimeService` for `SGameEventImpl`/`IGameEventImpl1` returns it, `GameEventImpl`'s
`QueryInterface` accepts it, and `GameEventImpl`'s table holds `XGameEventWrite` at slot 3. The
title asks whether `XGameEvent` (20) is available, then writes an event, while it loads the story.

An event goes to the title's service, which "drops the event with no notification" when its name
is not in the service configuration. Offline (no network on the title's behalf), hle logs the
event and drops it, answering `S_OK`.

Source: public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgameevent/functions/xgameeventwrite,
`XGameEvent.h` (PC GDK). Observed — `local/runtime-probe/probe.py` with this GUID; the PC
runtime's `GetServiceGuid` (+0x14bb0), `QueryInterface` (+0x1355a0) and `GameEventImpl`'s table
read with its public PDB under cdb; the trap of slot 3 in `tempo run` on the title.
Used by: `tempo_hle::xgameruntime::game_event`.

## The async library: a provider is told Begin, DoWork, GetResult, Cancel and Cleanup

`XAsyncOp`: Begin 0, DoWork 1, GetResult 2, Cancel 3, Cleanup 4. `XAsyncProviderData` is
`{ XAsyncBlock* async; size_t bufferSize; void* buffer; void* context; }`; `XAsyncBlock` is
`{ XTaskQueueHandle queue; void* context; XAsyncCompletionRoutine* callback; 32 internal bytes }`.
Begin runs synchronously inside `XAsyncBegin`. DoWork runs when `XAsyncSchedule` has scheduled
work; the provider then calls `XAsyncComplete` with the payload size, or schedules more and returns
E_PENDING. `XAsyncComplete`'s result should not be E_PENDING; the size is ignored for an error.
Cleanup runs "when the call has completely finished". A null block queue means the process task
queue; with none, the call fails with E_NO_TASK_QUEUE (0x800701AB). Status is E_PENDING until
complete, E_ABORT when canceled. `XAsyncGetResult` gives E_INVALIDARG for a different identity and
E_NOT_SUPPORTED for a call with no payload; after it, the block is no longer associated with the
call. Not stated, and chosen here: a failure DoWork returns (other than E_PENDING) completes the
call with it; Cleanup runs at completion when there is no payload, else after `XAsyncGetResult`.

Source: public — `XAsync.h`, `XAsyncProvider.h` and `winerror.h` (PC GDK and Windows SDK);
https://learn.microsoft.com/en-us/gaming/gdk/docs/features/common/async/async-programming-model,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xasyncprovider/enums/xasyncop,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xasyncprovider/functions/xasynccomplete,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xasyncprovider/functions/xasyncgetresult
Used by: `tempo_hle::xasync`.

## Task queues: two ports, four dispatch modes, termination cancels what is pending

`XTaskQueueDispatchMode`: Manual 0 (queued until `XTaskQueueDispatch`), ThreadPool 1 (on the
system thread pool, in parallel), SerializedThreadPool 2 (on the thread pool, one at a time, in
order), Immediate 3 (run at once on the submitting thread). Ports: Work 0, Completion 1.
`XTaskQueueDispatch` runs one callback on the calling thread, waiting up to the timeout (INFINITE
allowed), and returns whether it did; false once the queue is terminated. Terminate invokes every
pending callback of both ports with `canceled` true (work port first), makes new submissions fail
with E_ABORT, then calls the termination callback; `wait` makes it return only after. A monitor is
called whenever a callback is submitted. Handles are reference counted (`XTaskQueueDuplicateHandle`
adds one, `XTaskQueueCloseHandle` drops one). By default the process task queue uses the thread
pool for both ports; `XTaskQueueGetCurrentProcessTaskQueue` returns false when it was set to null,
and the caller closes the handle it gets.

Source: public — `XTaskQueue.h` (PC GDK);
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xtaskqueue/enums/xtaskqueuedispatchmode,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xtaskqueue/functions/xtaskqueuedispatch,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xtaskqueue/functions/xtaskqueueterminate,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xtaskqueue/functions/xtaskqueueregistermonitor,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xtaskqueue/functions/xtaskqueueclosehandle,
https://learn.microsoft.com/en-us/gaming/gdk/docs/features/common/async/async-task-queue-design
Used by: `tempo_hle::taskqueue`.

## The connectivity hint and the change registrations

`XNetworkingConnectivityHint` is `{ u32 connectivityLevel; u32 connectivityCost; u32
ianaInterfaceType; bool networkInitialized, approachingDataLimit, overDataLimit, roaming; }`, level
None = 1. `XNetworkingRegisterConnectivityHintChanged` and `XUserRegisterForChangeEvent` take
(queue, context, callback, token out); their unregister functions take (token, wait) and return
bool.

Source: public — `XNetworking.h`, `XUser.h` (PC GDK).
Used by: `tempo_hle::xgameruntime`.

## {D722B373-8C4D-4692-9E51-D6AD9B37AA7D} is accessibility (XAccessibility)

The title asks for it with the provider `{3E241977-6237-41E9-8559-102C2D9983F1}`, which the PC
runtime's PDB names as the service GUID of `SGameAccessibilityImpl`
(`GameRuntimeService<…SGameAccessibilityImpl…>::GetServiceGuid` loads it). Its table
(`GameAccessibilityImpl::vftable`, for the chained interfaces `IGameAccessibilityImpl2/1`): after
the three IUnknown methods, 3 XClosedCaptionGetProperties, 4 XClosedCaptionSetEnabled,
5 XHighContrastGetMode, 6 XSpeechToTextSetPositionHint, 7 XSpeechToTextSendString,
8 XSpeechSynthesizerEnumerateInstalledVoices, 9 XSpeechSynthesizerCreate,
10 XSpeechSynthesizerCloseHandle, 11 XSpeechSynthesizerSetDefaultVoice,
12 XSpeechSynthesizerSetCustomVoice, 13 XSpeechSynthesizerCreateStreamFromText,
14 XSpeechSynthesizerCloseStreamHandle, 15 XSpeechSynthesizerGetStreamDataSize,
16 XSpeechSynthesizerGetStreamData, 17 XSpeechToTextBeginHypothesisString,
18 XSpeechToTextUpdateHypothesisString, 19 XSpeechToTextFinalizeHypothesisString,
20 XSpeechToTextCancelHypothesisString, 21 XSpeechSynthesizerCreateStreamFromSsml; slot 22 is the
destructor.

The title calls slot 9 through its runtime shim at +0x55dce7c with one pointer, the address of a
handle in an object of its own (+0xa0), from +0x5a75f99 only when that handle is 0. A negative
HRESULT returns at once: the object keeps no synthesizer and nothing else is done.

`hle` makes no synthesizer: `XSpeechSynthesizerCreate` returns E_NOTIMPL and leaves the handle as
it was.

Source: observed — `local/tools/guidsym.py` on both GUIDs and the entries of
`GameAccessibilityImpl::vftable` in the PDB of the public PC runtime (dbghelp, the DLL mapped
without running it); the title disassembled at +0x55dce7c..+0x55dceef and +0x5a75f80..+0x5a75fcf.
Public — the family's published functions,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xaccessibility/xaccessibility_members.
Used by: `tempo_hle::xgameruntime::accessibility`.

## {B09D803C-2414-4A05-82C6-66DFDC9E9A44} and {2D42FEA5-E71D-4B76-97CD-C50AFBB3AE5D} are the store (XStore), one table

After A on the first screen the title asks for both with the provider
`{0DD112AC-7C24-448C-B92B-3960FB5BD30C}`, which the PC runtime's PDB names as the service GUID of
`SStoreImpl` (`GameRuntimeService<GameRuntimeAPI<SStoreImpl,IStoreImpl6,…,IStoreImpl1>>::GetServiceGuid`).
One table answers both (`StoreImpl::vftable`, for the chained interfaces `IStoreImpl6` to
`IStoreImpl1`): after the three IUnknown methods, 3 XStoreCreateContext, 4
XStoreCloseContextHandle, and so on in the order of `hle`'s list, to 71
XStoreAcquireLicenseForDurablesAsync and 72 XStoreAcquireLicenseForDurablesResult.

The title makes a context for its user (slot 3), then asks for the licenses of two durables,
9PN4LLBR8RCH and 9PLVSSH8849X (slot 71 on the second interface, then slot 72). When both calls fail
it goes on.

A durable's first license needs the store service ("If it's the first time the device is
acquiring the license, a service call is made, therefore requiring an online connection"). The
store's network error is `E_GAMESTORE_NETWORK_ERROR`, 0x89245301 ("The game failed to communicate
with the store network"). `hle` is offline (no network on the title's behalf), so it makes the
context and fails the license calls with that error. The other methods trap by name.

Source: observed — `local/tools/guidsym.py` on the three GUIDs and `local/tools/vtables.py` on
`StoreImpl::vftable` in the PDB of the public PC runtime; `tempo run` on the title with a local
stub logging the calls (context, the two store IDs, the run going on past the failures). Public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xstore/functions/xstorecreatecontext,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xstore/functions/xstoreacquirelicensefordurablesasync,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/errorcodes (game store codes).
Used by: `tempo_hle::xgameruntime::store`.

## {2549F142-6419-4A06-97B5-931AAB7C2F34} is the game (XGame): its title ID comes from the game config

The title asks for it with the provider `{973A344E-24BF-4D0F-8457-56C534892B29}`, which the PC
runtime's PDB names as the service GUID of `SGameImpl`
(`GameRuntimeService<…SGameImpl…>::GetServiceGuid` loads it). Its table (`GameImpl::vftable`, for
the chained interfaces `IGameImpl3/2/1`): after the three IUnknown methods, 3 XGameGetXboxTitleId,
4 XLaunchNewGame, 5 a function shared with another table (identical functions folded), taken to be
XLaunchRestartOnCrash, the third function `XGame.h` declares after the other two; slot 6 is the
destructor.

`HRESULT XGameGetXboxTitleId(uint32_t* titleId)` gives the game's title ID, which the developer sets
in `MicrosoftGame.config`; without one it returns `HRESULT_FROM_WIN32(ERROR_NOT_FOUND)`. The title's
config has one `TitleId` element whose text is eight hexadecimal digits. The title calls slot 3
through its runtime shim at +0x55dd264 with one pointer.

`hle` reads the element from `MicrosoftGame.config` in the title's folder.

Source: observed — `local/tools/guidsym.py` on both GUIDs and the entries of `GameImpl::vftable` in
the PDB of the public PC runtime; the title disassembled at +0x55dd264..+0x55dd2b8; its
`MicrosoftGame.Config`. Public — `XGame.h` (PC GDK);
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgame/xgame_members,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xgame/functions/xgamegetxboxtitleid.
Used by: `tempo_hle::xgameruntime::game`.

## {1861CF2E-E18B-4834-A9F5-B4A4E6EFB4CF} is the system (XSystem): the sandbox is RETAIL

The title asks for it with the provider `{E349BD1A-FC20-4E40-B99C-4178CC6B409F}`, which the PC
runtime's PDB names as the service GUID of `SSystemImpl`
(`GameRuntimeService<…SSystemImpl…>::GetServiceGuid` loads it). Its table (`SystemImpl::vftable`,
for the chained interfaces `ISystemImpl5/4/3/2/1`): after the three IUnknown methods,
3 XSystemGetConsoleId, 4 XSystemGetXboxLiveSandboxId, 5 XSystemGetAppSpecificDeviceId,
6 XSystemHandleTrack, 7 XSystemIsHandleValid, then two functions shared with other tables; slot 10
is the destructor.

`HRESULT XSystemGetXboxLiveSandboxId(size_t sandboxIdSize, char* sandboxId, size_t*
sandboxIdUsed)` writes the device's sandbox; a size below `XSystemXboxLiveSandboxIdMaxBytes` (16)
returns `HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)`. The sandbox "defaults to 'RETAIL'", which
is also the retail environment's. The title calls slot 4 through its runtime shim at +0x55deaf4,
passing its three arguments on.

`hle` is a retail device: `RETAIL`, its terminator counted in the size used.

`HRESULT XSystemGetConsoleId(size_t consoleIdSize, char* consoleId, size_t* consoleIdUsed)`
writes the device's console ID, which "uniquely identifies an Xbox device for Xbox Live for
development scenarios only" and is used "for logging and management purposes"; a size below
`XSystemConsoleIdBytes` (39) returns `HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)`. The title
calls slot 3 after loading a save (observed: the trap `xgameruntime!SystemImpl::XSystemGetConsoleId`
from <exe>+0x55dd1a3, 55 s into a run started with one). The ID's form is not documented, so
`hle`'s is a choice of ours: `{00000000-0000-0000-0000-000000000000}`, 38 characters, which with its
terminator fill the 39 bytes, the size used.

`HRESULT XSystemGetAppSpecificDeviceId(size_t appSpecificDeviceIdSize, char*
appSpecificDeviceId, size_t* appSpecificDeviceIdUsed)` "returns a unique value from the console
that is specific to caller's title ID"; a size below `XSystemAppSpecificDeviceIdBytes` (45) returns
`HRESULT_FROM_WIN32(ERROR_INSUFFICIENT_BUFFER)`. The title calls slot 5 right after slot 3
(observed: the trap from <exe>+0x55dd237). Its form is not documented either: `hle`'s is 44 `0`
characters, which with the terminator fill the 45 bytes.

Source: observed — `local/tools/guidsym.py` on both GUIDs and the entries of `SystemImpl::vftable`
in the PDB of the public PC runtime; the title disassembled at +0x55deaf4..+0x55deb6e. Public —
`XSystem.h` (PC GDK);
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xsystem/functions/xsystemgetxboxlivesandboxid,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xsystem/functions/xsystemgetconsoleid,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/system/xsystem/functions/xsystemgetappspecificdeviceid.
Used by: `tempo_hle::xgameruntime::system`.

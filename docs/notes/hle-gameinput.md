# Input (GameInput)

The title imports one function from `GameInput`, by ordinal, and calls it once on the way to the
first screen.

## GameInput ordinal 1 is GameInputCreate

Source: observed — the export table of the host's `C:\Windows\System32\GameInput.dll` (Windows 11,
10.0.26300): 1 GameInputCreate, 2 DllCanUnloadNow, 3 DllGetClassObject.
Used by: `tempo_hle` (the table's `GameInput` binding).

## GameInputCreate(IGameInput** out) gives an IGameInput

`HRESULT GameInputCreate(IGameInput** gameInput)`. `IGameInput` (IID
`{11BE2A7E-4254-445A-9C09-FFC40F006918}`) derives from IUnknown; its methods after QueryInterface,
AddRef and Release, in table order: GetCurrentTimestamp, GetCurrentReading, GetNextReading,
GetPreviousReading, GetTemporalReading, RegisterReadingCallback, RegisterDeviceCallback,
RegisterGuideButtonCallback, RegisterKeyboardLayoutCallback, StopCallback, UnregisterCallback,
CreateDispatcher, CreateAggregateDevice, FindDeviceFromId, FindDeviceFromObject,
FindDeviceFromPlatformHandle, FindDeviceFromPlatformString, EnableOemDeviceSupport, SetFocusPolicy.

Source: public — `GameInput.h` in the PC GDK (`windows/include`);
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/functions/gameinputcreate,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/interfaces/igameinput/igameinput
Used by: `tempo_hle::gameinput`.

## RegisterDeviceCallback reports the devices present, then changes

`RegisterDeviceCallback(device, inputKind, statusFilter, enumerationKind, context, callback,
token*)`: enumeration kinds NoEnumeration 0, AsyncEnumeration 1, BlockingEnumeration 2. With an
enumeration the callback is first called for each device already connected that matches; after,
for each change of a matching device's status. The callback is `(token, context, device,
timestamp, currentStatus, previousStatus)`. A callback token is a u64, 0 meaning none
(`GAMEINPUT_INVALID_CALLBACK_TOKEN_VALUE`).

Source: public — `GameInput.h` in the PC GDK;
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/interfaces/igameinput/methods/igameinput_registerdevicecallback
Used by: `tempo_hle::gameinput`.

## Input kinds, device statuses and gamepad buttons are bit flags

`GameInputKind`: Controller 0xE, Keyboard 0x10, Mouse 0x20, Gamepad 0x40000 (others in the
header). `GameInputDeviceStatus`: NoStatus 0, Connected 0x1, InputEnabled 0x2.
`GameInputGamepadButtons`: Menu 0x1, View 0x2, A 0x4, B 0x8, X 0x10, Y 0x20, DPadUp 0x40,
DPadDown 0x80, DPadLeft 0x100, DPadRight 0x200, LeftShoulder 0x400, RightShoulder 0x800,
LeftThumbstick 0x1000, RightThumbstick 0x2000.

Source: public — `GameInput.h` in the PC GDK;
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/enums/gameinputkind,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/enums/gameinputgamepadbuttons
Used by: `tempo_hle::gameinput`.

## A blocking enumeration calls back for every device before RegisterDeviceCallback returns

With `GameInputBlockingEnumeration` (2) the initial round of callbacks, one for each connected
device that matches, runs before `RegisterDeviceCallback` returns.

Source: public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/deprecated/enums/gameinputenumerationkind
Used by: `tempo_hle::gameinput`.

## GameInput timestamps are microseconds

The timestamps GameInput gives (a reading's, a device callback's, `GetCurrentTimestamp`) count
microseconds.

Source: public —
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/interfaces/igameinputreading/methods/igameinputreading_gettimestamp
Used by: `tempo_hle::gameinput`.

## The title registers for gamepads and keyboards, both blocking

Up to the first screen the title calls `RegisterDeviceCallback` twice: right after
`GameInputCreate` with device null, kind Gamepad, status filter Connected, blocking enumeration,
a context and a callback; about 1.7 s later the same for kind Keyboard, with context null. It
never calls another `IGameInput` method while no device is connected.

Source: observed — hle's log of `RegisterDeviceCallback` (kind 0x40000 then 0x10, status 0x1,
enumeration 2) in `tempo run` on the title, with every other method a trap.
Used by: `tempo_hle::gameinput`.

## IGameInputDevice's table, and GetDeviceInfo returns the info's address

`IGameInputDevice` (IID `{31DD86FB-4C1B-408A-868F-439B3CD47125}`) after IUnknown's three:
GetDeviceInfo, GetDeviceStatus, GetBatteryState, CreateForceFeedbackEffect,
IsForceFeedbackMotorPoweredOn, SetForceFeedbackMotorGain, SetHapticMotorState, SetRumbleState,
SetInputSynchronizationState, SendInputSynchronizationHint, PowerOff, CreateRawDeviceReport,
GetRawDeviceFeature, SetRawDeviceFeature, SendRawDeviceOutput, SendRawDeviceOutputWithResponse,
ExecuteRawDeviceIoControl, AcquireExclusiveRawDeviceAccess, ReleaseExclusiveRawDeviceAccess.
In this version `GetDeviceInfo()` takes no argument and returns `GameInputDeviceInfo const*`,
memory the device owns (later versions return an HRESULT and write the pointer).

`GameInputDeviceInfo` in this version, 0x140 bytes: `infoSize` u32 at 0x0, `vendorId` u16 0x4,
`productId` u16 0x6, `revisionNumber` u16 0x8, `interfaceNumber` u8 0xA, `collectionNumber` u8
0xB, `usage` (page, id: u16 each) 0xC, `hardwareVersion` and `firmwareVersion` (four u16 each)
0x10 and 0x18, `deviceId` and `deviceRootId` (`APP_LOCAL_DEVICE_ID`, 32 bytes each) 0x20 and 0x40,
`deviceFamily` i32 0x60, `capabilities` 0x64, `supportedInput` 0x68, `supportedRumbleMotors`
0x6C, then twelve u32 counts from 0x70 (input, output and feature reports; controller axes,
buttons and switches; touch points and sensors; force feedback and haptic motors; device
strings; descriptor size) and twenty pointers from 0xA0 to 0x140 (report, controller, keyboard,
mouse, touch, motion, arcade stick, flight stick, gamepad, racing wheel, UI navigation and motor
infos; display name, device strings, descriptor), null when the device has none.
`GameInputFamilyVirtual` is -1.

Source: public — `GameInput.h` in the PC GDK (`windows/include`, the interface the title's calls
match); https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/deprecated/interfaces/igameinputdevice/methods/igameinputdevice_getdeviceinfo
(the method's later signature and version history).
Used by: `tempo_hle::gameinput`.

## SetRumbleState on a device without rumble motors has no effect

`IGameInputDevice::SetRumbleState(GameInputRumbleParams const* params)` returns nothing; the
parameters are four floats (low frequency, high frequency, left trigger, right trigger), each an
intensity from 0 to 1. On a device that has no rumble motors, or one disconnected, it has no
effect. Our gamepad reports no rumble motors (`supportedRumbleMotors` 0), so the method does
nothing.

After A the title calls it on the gamepad (observed: a trap at the slot in our run, the four floats
logged by a local stub).

Source: public — `GameInput.h` in the PC GDK (`windows/include`);
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/interfaces/igameinputdevice/methods/igameinputdevice_setrumblestate
("On devices that have been disconnected, or devices with no rumble motors, calling the
SetRumbleState method has no effect").
Used by: `tempo_hle::gameinput::SetRumbleState`.

## The title's device callback reads only the device's ID

Called with a gamepad that is Connected, the title's callback calls `GetDeviceInfo` (slot 3), takes
the pointer it returns in `rax`, copies the 32 bytes at +0x20 (`deviceId`) and keeps the device;
it calls no other device method.

Source: observed — `tempo run` on the title with hle calling the gamepad callback with a device
whose methods all trap: one call to `GetDeviceInfo`, from +0x2211d75; the code around it
(+0x2211d10..+0x2211d97) reads 32 bytes at `[rax+0x20]`.
Used by: `tempo_hle::gameinput`.

## GetCurrentReading gives the latest reading, and GetGamepadState reads it as a gamepad

`GetCurrentReading(inputKind, device, IGameInputReading**)` gives the most recent reading of the
input stream that has one of the kinds asked, from `device` when it is not null. `IGameInputReading`
(IID `{2156947A-E1FA-4DE0-A30B-D812931DBD8D}`) after IUnknown's three: GetInputKind,
GetSequenceNumber, GetTimestamp, GetDevice, GetRawReport, GetControllerAxisCount,
GetControllerAxisState, GetControllerButtonCount, GetControllerButtonState,
GetControllerSwitchCount, GetControllerSwitchState, GetKeyCount, GetKeyState, GetMouseState,
GetTouchCount, GetTouchState, GetMotionState, GetArcadeStickState, GetFlightStickState,
GetGamepadState (slot 22), GetRacingWheelState, GetUiNavigationState.
`bool GetGamepadState(GameInputGamepadState*)` writes `buttons` (u32) then six floats
(leftTrigger, rightTrigger, leftThumbstickX/Y, rightThumbstickX/Y; triggers 0 to 1, sticks -1 to
1) and returns true for a gamepad reading. A reading is a COM object: it lives until its last
Release.

Source: public — `GameInput.h` in the PC GDK;
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/interfaces/igameinput/methods/igameinput_getcurrentreading,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/interfaces/igameinputreading/methods/igameinputreading_getgamepadstate,
https://learn.microsoft.com/en-us/gaming/gdk/docs/reference/input/gameinput/structs/gameinputgamepadstate
Used by: `tempo_hle::gameinput`.

## Once a gamepad is connected the title polls it every frame, and A leaves the first screen

With one gamepad connected the title calls, once a frame, `GetCurrentReading(Gamepad, device)`,
`GetGamepadState` on the reading and Release. No other `IGameInput`, device or reading method is
called up to the first screen. With A (0x4) held for 0.3 s on the first screen and then released,
the title leaves it: its next call that hle lacks, 22 ms after the release, is
`xapu!XApuEnqueueCommand`.

Source: observed — `tempo run` on the title with a local hle change reporting one gamepad, readings
whose methods trap except `GetGamepadState`, and A held from 14.0 s to 14.3 s after the first
reading (log: GetCurrentReading from +0x2211ba3, GetGamepadState from +0x6aedaa).
Used by: `tempo_hle::gameinput`.

With hle's gamepad fed by the window's keys (`WM_KEYDOWN` / `WM_KEYUP` of 'A' posted to the
window from another process, 0.3 s apart), the same happens: in the presented image, read back
from the GPU, the A glyph beside "PLAYER" turns from white to grey on the first frame after the
press and stays grey after the release; 61 ms after the release, before the title draws another
screen, it calls `xapu!XApuEnqueueCommand` from +0x4ee997d.

Source: observed — `tempo run` on the title, keys posted with `PostMessage` by a local script,
every presented frame read back from frame 150 to 177 (frames 150-169 identical; from 170 on,
2910 pixels in the box (3702, 2044)-(3762, 2104) of 3840 x 2160 differ).

## The window's keyboard reaches the title's thread as WM_KEYDOWN and WM_KEYUP

`PeekMessageA(MSG*, hwnd, min, max, remove)` returns nonzero when it gives a posted message in
`*msg` (`hwnd`, `message` u32, `wParam`, `lParam`, ...). A key press on the focused window posts
`WM_KEYDOWN` (0x100) to the window's thread and its release `WM_KEYUP` (0x101), the virtual-key
code in `wParam`; `WM_SYSKEYDOWN`/`WM_SYSKEYUP` (0x104/0x105) are the same with Alt or F10.
Virtual-key codes: letters are their uppercase ASCII ('A' 0x41), Enter 0x0D, Escape 0x1B, Tab
0x09, Backspace 0x08, Left 0x25, Up 0x26, Right 0x27, Down 0x28. A message posted with
`PostMessage` to the window arrives the same way, whether the window has focus or not.

Source: public — https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-peekmessagea,
https://learn.microsoft.com/en-us/windows/win32/inputdev/wm-keydown,
https://learn.microsoft.com/en-us/windows/win32/inputdev/virtual-key-codes,
https://learn.microsoft.com/en-us/windows/win32/api/winuser/nf-winuser-postmessagea
Used by: `tempo_hle::window`, `tempo_hle::gameinput`.

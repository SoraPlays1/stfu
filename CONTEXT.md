# STFU

A desktop companion that tells someone they are being too loud while they play. It watches one microphone and warns only the person talking.

## Language

### People and sound

**Talker**:
The person whose loudness is being watched, and the only one who sees a Warning.
_Avoid_: Speaker (also means the audio device), user

**Voice**:
Any sound the Talker makes with their mouth, including talking, shouting and laughing.
_Avoid_: Noise, audio, input

**Bump**:
A brief sound that is not Voice, such as a knocked desk or a key press. It never causes a Warning, however loud it is.
_Avoid_: Spike, noise

### Loudness

**Usual Level**:
How loud the Talker's Voice is when they talk normally into their chosen microphone.
_Avoid_: Baseline, average

**Limit**:
The loudness the Talker's Voice should stay under. It belongs to one microphone, because the same Voice measures differently on another.
_Avoid_: Threshold, gate, sensitivity

**Too Loud**:
The state of Voice being over the Limit for longer than a Bump lasts.
_Avoid_: Clipping, peaking

**Calibration**:
Listening to the Talker speak normally to find their Usual Level and place the Limit above it.
_Avoid_: Setup, training

### Telling the Talker

**Warning**:
The message shown while the Talker is Too Loud.
_Avoid_: Notification (means a Windows pop-up), alert, alarm

**Overlay**:
The see-through layer above the game where the Warning appears.
_Avoid_: Popup, toast, HUD

**Linger**:
How long the Warning stays after the Talker stops being Too Loud.
_Avoid_: Cooldown, timeout, delay

**Chime**:
The optional sound played once when a Warning appears. It is either the built-in one or a sound the Talker added.
_Avoid_: Alarm, beep

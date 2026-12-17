REM COMMENT "EAC: multiple WAV files with gaps (noncompliant)"
PERFORMER "Gap Band"
TITLE "Gaps Appended"
FILE "01 - One.wav" WAVE
  TRACK 01 AUDIO
    TITLE "One"
    INDEX 01 00:00:00
  TRACK 02 AUDIO
    TITLE "Two"
    INDEX 00 04:10:20
FILE "02 - Two.wav" WAVE
    INDEX 01 00:00:00
  TRACK 03 AUDIO
    TITLE "Three"
    INDEX 00 03:00:00
FILE "03 - Three.wav" WAVE
    INDEX 01 00:00:00

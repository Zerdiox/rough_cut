# app-start Specification

## Purpose

Defines how RoughCut starts: as one program with nothing else to install, what happens the first
time it runs, and what the user is told when it cannot get ready.

## Requirements

### Requirement: One program, nothing to install
RoughCut SHALL be a single program file that runs on Windows 10 and 11 without installing anything
else. The video tools it needs SHALL be part of that file. RoughCut SHALL NOT need an internet
connection to start or to play a recording.

#### Scenario: A PC that has never had RoughCut
- **WHEN** the user downloads RoughCut onto a PC with no video software and starts it
- **THEN** RoughCut opens and can play a recording, with nothing else installed and no network used

### Requirement: The first start prepares the built-in tools
The first time RoughCut runs, and the first time after an update that changes its tools, it SHALL
prepare them in its own folder under the user's Windows profile and show that it is doing so, with
progress. Later starts SHALL NOT repeat this. Tools prepared by an earlier version SHALL be removed.

#### Scenario: First start
- **WHEN** RoughCut is started for the first time
- **THEN** the window says it is getting ready and shows progress, and then becomes usable

#### Scenario: Second start
- **WHEN** RoughCut is started again
- **THEN** it is usable at once, with no getting-ready message

#### Scenario: Interrupted preparation
- **WHEN** the PC loses power or RoughCut is ended while it is getting ready
- **THEN** the next start prepares the tools again from the beginning and ends with working tools

### Requirement: A failed start says why, in plain words
When RoughCut cannot get its tools ready, it SHALL say what is wrong in words a non-technical user
understands and what to do about it, and SHALL NOT leave a window that looks ready but is not. It
SHALL tell apart at least: too little free disk space, saying how much is needed; tools that exist
but are kept from running, as antivirus software does; and a missing graphics component that
playing video needs.

#### Scenario: Not enough disk space
- **WHEN** the disk has less free space than the tools need
- **THEN** a message says how much space is needed and how much is free, and nothing half-prepared
  is left behind

#### Scenario: Tools kept from running
- **WHEN** the tools are prepared but do not start
- **THEN** a message says RoughCut's tools are being blocked, names the folder they are in, and
  suggests checking the antivirus program

#### Scenario: Missing graphics component
- **WHEN** the PC lacks the graphics component the player needs
- **THEN** a message names what is missing and says that installing or updating the graphics driver
  provides it

### Requirement: Versions and licences can be read in the program
RoughCut SHALL offer an About view that shows its own version, the versions of the video tools
built into it, their licences, and where the source code of those tools can be obtained.

#### Scenario: Opening About
- **WHEN** the user opens About
- **THEN** RoughCut's version, each built-in tool with its version and licence, and where to get the
  tools' source are shown

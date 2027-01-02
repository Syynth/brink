# Changelog

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.0.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).

## [Unreleased]

## [0.0.19](https://github.com/Syynth/brink/compare/brink-codegen-json-v0.0.18...brink-codegen-json-v0.0.19) - 2027-01-02

### Other

- *(codegen-json)* count today's tier-4 stories

## [0.0.18](https://github.com/Syynth/brink/compare/brink-codegen-json-v0.0.11...brink-codegen-json-v0.0.18) - 2027-01-02

### Added

- write an .ink story as ink JSON (experimental)
- *(codegen-json)* write a program as ink JSON, in ink's layout ([#3538](https://github.com/Syynth/brink/pull/3538))

### Fixed

- a divert out of a choice's text or a string keeps the text so far
- *(ink)* a block can be in the first part of `{a|b}` ([#3933](https://github.com/Syynth/brink/pull/3933))
- *(codegen-json)* `Mood(2)` is given the list's name, as in ink

### Other

- Merge remote-tracking branch 'origin/main' into claude/nested-blocks-in-text-179886080720969
- pin a multi-line block inside a tag as a known mismatch
- *(tier4)* cases for blocks inside an inline branch and empty branches
- *(tier4)* cases for the blocks in text that #3932 fixed
- *(codegen-json)* one more story matches ink ([#3924](https://github.com/Syynth/brink/pull/3924))
- *(tier4)* count the cases from both branches
- *(codegen-json)* counts with the new test cases
- Merge branch 'claude/ink-layout' into claude/ink-shuffle-seeds
- sweep converter mentions after pipeline retirement ([#544](https://github.com/Syynth/brink/pull/544))
- retire the converter pipeline — remove brink-converter, brink-json, brink-codegen-json ([#544](https://github.com/Syynth/brink/pull/544))

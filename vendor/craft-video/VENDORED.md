# craft-video (vendored)

craft-video is a path crate, copied from the Madboly1 fork of storytold/craft-libs so the
H.264 High 10 / High 4:2:2 decode work can ship without a git dependency outside
https://github.com/storytold/.

- Source: https://github.com/Madboly1/craft-libs, branch h264-high10-422-pin, commit
  da6ba151e89f43e3ce0a05dfdf300f581a0279bf, original path crates/video
- Upstream work: https://github.com/storytold/craft-libs/pull/1567, contributed by
  @pderosnepro-cmd (issue https://github.com/storytold/craft-libs/issues/1566)
- Licence: MIT OR Apache-2.0, both texts sit beside this file
- Only craft-media and craft-media-testkit still come from the network, pinned to
  storytold/craft-libs rev b577b219e96a1aa8cba5ed2966c6b32ea9cfc7b2, the same commit the rest
  of this workspace uses.

When upstream merges, delete this directory and point craft-video back at the storytold/craft-libs
commit in the root Cargo.toml. The fork stays as the provenance record.

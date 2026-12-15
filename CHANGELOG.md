# Changelog

## Unreleased

- The Laser panel has a Count parts switch for production work. Switched
  on, it shows how many parts are done, a Parts wanted box and a Reset
  button, and the Start button names the next part, for example "Start part
  4 of 20". A part counts only when its job runs to the end: a stopped or
  failed job, an Emergency Stop, a frame and a generated test do not count,
  and a stopped job that is finished with Continue counts once. Reaching the
  number wanted shows a notice and blocks nothing. The count is saved in the
  project and is not changed by undo. It works on every laser. Left off,
  projects and jobs are exactly as before.

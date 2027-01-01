# Pixel-check fixtures

Frames of real games, 640x360, for the tests in `app/src/pixelcheck.rs`. The checks look at a few places only: the bar
across the top, the clock, the team cash. Everything else is painted grey, so no player names or chat are in them.
The file name says what the frame shows and on which map: `match` (a round going on), `dead` (waiting to come back),
`menu`, `loading`, `mapcard` (the map's name on a loading screen), `results`, `knockout`, `range` (practice range), `summary` (the summary bar) and `tab` (the
scoreboard held open).

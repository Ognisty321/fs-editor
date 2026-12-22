// A smoke test that uses the window at random: FSED_SMOKE_MONKEY="seed,steps" triggers commands,
// presses keys, drags the mouse and changes what the dialogs hold, and stops the program when
// undoing everything and redoing it gives other lines than there were.
#pragma once

class MainWindow;

// Starts it on the open window; the program ends with it: 0, or 3 when the check failed.
void startSmokeMonkey(MainWindow &w);

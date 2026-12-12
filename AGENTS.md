# EngineSynth audio reports

Use the waveform player in the original EngineSynth audio review as the reference. Reuse `tools/listening_report` when building an HTML report.

- Show the selected version's waveform above its spectrogram, with time ticks, a moving playhead and click-to-seek. Keep the time and amplitude scales identical across versions. Update the plot, level measurements and WAV download with the selection.
- Put comparable versions in one clearly labeled switcher, such as Original / Revised. Use a separate selector for different engines or excerpts. Never present a comparison as concatenated or back-to-back playback.
- Switching versions must be gapless. Preload all takes in a comparison, start them together on one Web Audio clock, and crossfade their gains briefly (about 12 ms). Preserve playback position, playing or paused state, volume and loop. Never pause, replace a media source, reload, restart or seek to switch versions.
- Compare the same inputs and time range. Match listening loudness unless level is the subject of the comparison. Describe any gain changes and keep raw signal measurements separate.
- Check rapid switches during playback, paused switches, seeking, looping, keyboard controls, narrow screens and offline loading. Check the actual audio output for gaps or clicks, as a moving cursor alone cannot verify continuity.

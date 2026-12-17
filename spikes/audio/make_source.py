"""Writes a deterministic 60 s, 44.1 kHz, 16-bit stereo WAV for the audio spike (no external data)."""
import math, struct, sys, wave

rate, seconds = 44100, 60
state = 0x2545F491
frames = bytearray()
for n in range(rate * seconds):
    t = n / rate
    env = 0.5 + 0.5 * math.sin(2 * math.pi * 0.25 * t)
    state = (state * 1103515245 + 12345) & 0x7FFFFFFF
    noise = (state / 0x7FFFFFFF - 0.5) * 0.02
    left = env * 0.4 * math.sin(2 * math.pi * 220 * t) + 0.2 * math.sin(2 * math.pi * 1375 * t) + noise
    right = env * 0.4 * math.sin(2 * math.pi * 330 * t + 0.5) + 0.15 * math.sin(2 * math.pi * 3150 * t) - noise
    frames += struct.pack('<hh', int(left * 32767 * 0.9), int(right * 32767 * 0.9))
with wave.open(sys.argv[1], 'wb') as out:
    out.setnchannels(2); out.setsampwidth(2); out.setframerate(rate); out.writeframes(bytes(frames))

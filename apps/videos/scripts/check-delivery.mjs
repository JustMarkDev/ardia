import assert from "node:assert/strict";
import { execFileSync } from "node:child_process";

function inspect(file, width, height) {
  const { streams } = JSON.parse(execFileSync("ffprobe", [
    "-v", "error", "-show_streams", "-of", "json", file,
  ], { encoding: "utf8" }));
  const video = streams.find(stream => stream.codec_type === "video");
  assert.ok(video, `No video stream in ${file}`);
  assert.equal(video.width, width, file);
  assert.equal(video.height, height, file);
  assert.equal(video.avg_frame_rate, "60/1", file);
  assert.equal(video.color_space, "bt709", file);
  assert.ok(Number(video.nb_frames) > 0, `No frames in ${file}`);
  const audio = streams.find(stream => stream.codec_type === "audio");
  if (audio) {
    const delta = Math.abs(Number(audio.duration) - Number(video.duration));
    assert.ok(delta < 0.05, `Audio is ${audio.duration}s and video is ${video.duration}s in ${file}`);
  }
  return { frames: video.nb_frames, audio: Boolean(audio) };
}

const [master, web] = process.argv.slice(2);
assert.deepEqual(inspect(master, 3840, 2160), inspect(web, 1920, 1080));

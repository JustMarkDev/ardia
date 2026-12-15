import { AbsoluteFill, Img, interpolate, Sequence, staticFile, useCurrentFrame } from "remotion";
import { Audio } from "@remotion/media";
import { Headline } from "../../components/BrandMark";
import { FilmCamera } from "../../components/FilmCamera";
import { Stage } from "../../components/Stage";
import { loadDesignFonts } from "../../design/fonts";
import { clamp, smoothInOut } from "../../design/motion";
import { canvas, font, radius, light } from "../../design/tokens";

loadDesignFonts();

const source = "launch/daybreak.mp4";
const move = (frame: number, from: number, to: number) =>
  interpolate(frame, [from, to], [0, 1], { ...clamp, easing: smoothInOut });

function Search() {
  const frame = useCurrentFrame();
  return (
    <AbsoluteFill>
      <FilmCamera source={source} keys={[
        [0, -642, -258, 2720],
        [66, 152, 65, 1616],
        [94, 152, 65, 1616],
        [145, 610, 168, 4010],
        [300, 610, 168, 4010],
      ]} />
      <div style={{ position: "absolute", left: 86, top: 392 }}>
        <Headline text={"Find\na tab."} size={150} delay={129} />
      </div>
      <div style={{ position: "absolute", left: 92, top: 740, fontFamily: font.mono, fontSize: 36, opacity: move(frame, 151, 173) }}>⌘ L</div>
    </AbsoluteFill>
  );
}

function Collection() {
  const frame = useCurrentFrame();
  const iris = move(frame, 0, 31);
  const label = 1 - move(frame, 168, 196);
  return (
    <AbsoluteFill style={{ clipPath: `circle(${iris * 1510}px at 756px 610px)` }}>
      <Stage>
        <FilmCamera source={source} trim={310} keys={[
          [0, -503, -188, 2480],
          [43, -472, -176, 2430],
          [86, 765, -321, 3630],
          [163, 765, -321, 3630],
          [210, 157, 68, 1606],
          [393, 157, 68, 1606],
          [465, -61, -61, 2042],
        ]} />
        <div style={{ position: "absolute", left: 92, top: 409, opacity: label }}>
          <Headline text={"Tab\nfolders"} size={143} delay={74} />
        </div>
      </Stage>
    </AbsoluteFill>
  );
}

function Triptych() {
  const frame = useCurrentFrame();
  const exit = move(frame, 122, 160);
  return (
    <AbsoluteFill>
      <AbsoluteFill style={{ background: light.paper, opacity: move(frame, 0, 36) * (1 - exit) }} />
      {[0, 1, 2].map(index => {
        const open = move(frame, index * 16, index * 16 + 45);
        const leave = move(frame, 111 + index * 9, 147 + index * 9);
        const offset = (1 - open) * (index === 1 ? -980 : 980) + leave * (index === 1 ? 980 : -980);
        return (
          <div key={index} style={{
            position: "absolute", left: 66 + index * 604, top: 242 + offset,
            width: 580, height: 596, borderRadius: radius.frame, overflow: "hidden",
            boxShadow: light.shadow, transform: `rotate(${(index - 1) * (1 - open + leave) * 8}deg)`,
          }}>
            <Img src={staticFile(`shots/daybreak-${index + 1}.png`)} style={{
              width: "100%", height: "100%", objectFit: "cover",
              transform: `translateY(${-12 + 24 * open - 24 * leave}px) scale(1.05)`,
            }} />
          </div>
        );
      })}
    </AbsoluteFill>
  );
}

function Closing() {
  const frame = useCurrentFrame();
  const reveal = move(frame, 0, 67);
  const size = 192 * Math.pow(27, 1 - reveal);
  const mark = staticFile("brand/mark.svg");
  return (
    <AbsoluteFill style={{ alignItems: "center" }}>
      <Img src={mark} style={{ position: "absolute", width: 192, top: 306, opacity: move(frame, 58, 72) }} />
      <AbsoluteFill style={{
        maskImage: `url("${mark}")`, maskPosition: `center ${402 - size * 0.5 - (1 - reveal) * 710}px`,
        maskSize: `${size}px ${size}px`, maskRepeat: "no-repeat",
        opacity: 1 - move(frame, 60, 76),
      }}>
        <Sequence durationInFrames={77}><FilmCamera source={source} trim={775} keys={[[0, -61, -61, 2042], [76, -198, -141, 2316]]} /></Sequence>
      </AbsoluteFill>
      <div style={{ position: "absolute", top: 540 }}>
        <Headline text="Ardia" size={136} delay={57} />
      </div>
      <div style={{ position: "absolute", top: 722, fontFamily: font.mono, fontSize: 25, opacity: move(frame, 82, 108) }}>ardia.dev</div>
    </AbsoluteFill>
  );
}

export const meta = { width: canvas.width, height: canvas.height, fps: canvas.fps, durationInFrames: 891 };

export default function Daybreak() {
  return (
    <Stage>
      <Audio src={staticFile("launch/daybreak.wav")} />
      <Sequence name="Search open tabs" durationInFrames={310}><Search /></Sequence>
      <Sequence name="From search to folder" from={279} durationInFrames={465}><Collection /></Sequence>
      <Sequence name="Three destinations" from={503} durationInFrames={165}><Triptych /></Sequence>
      <Sequence name="Summit to Ardia" from={744}><Closing /></Sequence>
    </Stage>
  );
}

import "../styles/christmas.css";

export function mountChristmas(hero: HTMLElement) {
  const scene = document.createElement("div");
  scene.className = "christmas";
  scene.dataset.meadowKeepOut = "title";
  const greeting = document.createElement("span");
  greeting.className = "visually-hidden";
  greeting.setAttribute("role", "status");
  scene.append(greeting);

  function surprise(label: string, message: string) {
    const button = document.createElement("button");
    button.type = "button";
    button.setAttribute("aria-label", label);
    button.setAttribute("aria-pressed", "false");
    button.onclick = () => {
      const on = button.getAttribute("aria-pressed") !== "true";
      button.setAttribute("aria-pressed", String(on));
      greeting.textContent = on ? message : "";
    };
    return button;
  }

  const parcel = surprise("Christmas present", "A snowman popped out of the present. Merry Christmas!");
  parcel.dataset.surprise = "gift";
  const tree = surprise("Christmas tree lights", "The Christmas tree is glowing.");
  tree.dataset.surprise = "fir";
  scene.append(parcel, tree);

  const gifts = [
    ["red", "A tiny penguin popped out!"],
    ["green", "A little Christmas tree popped out!"],
    ["gold", "A striped candy cane popped out!"],
  ].map(([color, message]) => {
    const button = surprise(`Santa’s ${color} present`, message);
    button.dataset.delivery = color;
    button.hidden = true;
    return button;
  });

  hero.append(scene, ...gifts);
  return () => {
    scene.remove();
    for (const gift of gifts) gift.remove();
  };
}

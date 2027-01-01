// What the launcher knows about Minecraft's own settings: which control suits
// each one and which page of the game's options it belongs to. What an instance
// shows is whatever its options.txt holds, so every version lists its own
// settings, and one that isn't here still appears, under Other.
//
// `name` is the game's translation key. `plain` stands in for it when the game's
// language files aren't downloaded yet.

import type { GameOption } from './api';

export type Words = Record<string, string>;

type Choice = { value: string; name?: string; plain: string };
export type Control =
  | { kind: 'toggle' }
  | { kind: 'choice'; choices: Choice[] }
  | { kind: 'range'; min: number; max: number; step: number; whole?: boolean; show: (value: number, words: Words) => string }
  | { kind: 'key' }
  | { kind: 'language' }
  | { kind: 'text' };

export type Section = 'video' | 'sound' | 'controls' | 'chat' | 'accessibility' | 'skin' | 'other';
interface Known { section: Section; name: string; plain: string; control: Control }

const toggle: Control = { kind: 'toggle' };
const fill = (pattern: string | undefined, fallback: string, value: string | number) => (pattern ?? fallback).replace(/%(?:1\$)?s/, String(value)).replace('%%', '%');
const percent = (scale = 100) => (value: number) => `${Math.round(value * scale)}%`;
const part = (max = 1, step = 0.01, min = 0): Control => ({ kind: 'range', min, max, step, show: percent() });
const whole = (min: number, max: number, show: (value: number, words: Words) => string = String): Control => ({ kind: 'range', min, max, step: 1, whole: true, show });
const chunks = (value: number, words: Words) => fill(words['options.chunks'], '%s chunks', value);
const seconds = (value: number) => `${value} s`;
const choice = (...choices: [string, string | undefined, string][]): Control => ({ kind: 'choice', choices: choices.map(([value, name, plain]) => ({ value, name, plain })) });
const off = (words: Words) => words['options.off'] ?? 'Off';

const GRAPHICS = choice(['0', 'options.graphics.fast', 'Fast'], ['1', 'options.graphics.fancy', 'Fancy'], ['2', 'options.graphics.fabulous', 'Fabulous!']);

const TABLE: Record<Exclude<Section, 'other'>, Record<string, [string, string, Control]>> = {
  video: {
    graphicsPreset: ['options.graphics.preset', 'Preset', choice(['fast', 'options.graphics.fast', 'Fast'], ['fancy', 'options.graphics.fancy', 'Fancy'], ['fabulous', 'options.graphics.fabulous', 'Fabulous!'], ['custom', 'options.graphics.custom', 'Custom'])],
    graphicsMode: ['options.graphics', 'Graphics', GRAPHICS],
    fancyGraphics: ['options.graphics', 'Fancy graphics', toggle],
    renderDistance: ['options.renderDistance', 'Render distance', whole(2, 32, chunks)],
    simulationDistance: ['options.simulationDistance', 'Simulation distance', whole(5, 32, chunks)],
    viewDistance: ['options.renderDistance', 'Render distance', choice(['0', 'options.renderDistance.far', 'Far'], ['1', 'options.renderDistance.normal', 'Normal'], ['2', 'options.renderDistance.short', 'Short'], ['3', 'options.renderDistance.tiny', 'Tiny'])],
    fov: ['options.fov', 'FOV', { kind: 'range', min: -1, max: 1, step: 0.025, show: (value) => String(Math.round(70 + value * 40)) }],
    gamma: ['options.gamma', 'Brightness', part()],
    maxFps: ['options.framerateLimit', 'Max framerate', { kind: 'range', min: 10, max: 260, step: 10, whole: true, show: (value, words) => (value >= 260 ? (words['options.framerateLimit.max'] ?? 'Unlimited') : fill(words['options.framerate'], '%s fps', value)) }],
    inactivityFpsLimit: ['options.inactivityFpsLimit', 'Reduce fps when', choice(['minimized', 'options.inactivityFpsLimit.minimized', 'Minimized'], ['afk', 'options.inactivityFpsLimit.afk', 'AFK'])],
    enableVsync: ['options.vsync', 'VSync', toggle],
    fullscreen: ['options.fullscreen', 'Fullscreen', toggle],
    exclusiveFullscreen: ['options.exclusiveFullscreen', 'Exclusive fullscreen', toggle],
    guiScale: ['options.guiScale', 'GUI scale', whole(0, 8, (value, words) => (value ? String(value) : (words['options.guiScale.auto'] ?? 'Auto')))],
    ao: ['options.ao', 'Smooth lighting', choice(['0', 'options.ao.off', 'Off'], ['1', 'options.ao.min', 'Minimum'], ['2', 'options.ao.max', 'Maximum'])],
    renderClouds: ['options.renderClouds', 'Clouds', choice(['false', 'options.off', 'Off'], ['fast', 'options.clouds.fast', 'Fast'], ['true', 'options.clouds.fancy', 'Fancy'])],
    cloudRange: ['options.renderCloudsDistance', 'Cloud distance', whole(2, 128, chunks)],
    particles: ['options.particles', 'Particles', choice(['0', 'options.particles.all', 'All'], ['1', 'options.particles.decreased', 'Decreased'], ['2', 'options.particles.minimal', 'Minimal'])],
    entityShadows: ['options.entityShadows', 'Entity shadows', toggle],
    entityDistanceScaling: ['options.entityDistanceScaling', 'Entity distance', part(5, 0.25, 0.5)],
    mipmapLevels: ['options.mipmapLevels', 'Mipmap levels', whole(0, 4, (value, words) => (value ? String(value) : off(words)))],
    maxAnisotropyBit: ['options.maxAnisotropy', 'Anisotropic filtering', whole(1, 3, (value) => `${2 ** value}x`)],
    textureFiltering: ['options.textureFiltering', 'Texture filtering', choice(['0', 'options.textureFiltering.none', 'None'], ['1', 'options.textureFiltering.rgss', 'RGSS'], ['2', 'options.textureFiltering.anisotropic', 'Anisotropic'])],
    biomeBlendRadius: ['options.biomeBlendRadius', 'Biome blend', whole(0, 7, (value, words) => words[`options.biomeBlendRadius.${value * 2 + 1}`] ?? `${value * 2 + 1}x${value * 2 + 1}`)],
    prioritizeChunkUpdates: ['options.prioritizeChunkUpdates', 'Chunk builder', choice(['0', 'options.prioritizeChunkUpdates.none', 'Threaded'], ['1', 'options.prioritizeChunkUpdates.byPlayer', 'Semi blocking'], ['2', 'options.prioritizeChunkUpdates.nearby', 'Fully blocking'])],
    chunkSectionFadeInTime: ['options.chunkFade', 'Chunk fade time', { kind: 'range', min: 0, max: 2, step: 0.05, show: seconds }],
    weatherRadius: ['options.weatherRadius', 'Weather effect radius', whole(3, 10, (value, words) => fill(words['options.blocks'], '%s blocks', value))],
    cutoutLeaves: ['options.cutoutLeaves', 'See-through leaves', toggle],
    improvedTransparency: ['options.improvedTransparency', 'Improved transparency', toggle],
    vignette: ['options.vignette', 'Show vignette', toggle],
    bobView: ['options.viewBobbing', 'View bobbing', toggle],
    attackIndicator: ['options.attackIndicator', 'Attack indicator', choice(['0', 'options.off', 'Off'], ['1', 'options.attack.crosshair', 'Crosshair'], ['2', 'options.attack.hotbar', 'Hotbar'])],
    showAutosaveIndicator: ['options.autosaveIndicator', 'Autosave indicator', toggle],
    preferredGraphicsBackend: ['options.graphicsApi', 'Graphics API', choice(['default', 'options.graphicsApi.default', 'Default'], ['opengl', 'options.graphicsApi.opengl', 'Prefer OpenGL'], ['vulkan', 'options.graphicsApi.vulkan', 'Prefer Vulkan'])],
    reducedDebugInfo: ['options.reducedDebugInfo', 'Reduced debug info', toggle],
    useVbo: ['options.vbo', 'Use VBOs', toggle],
    anaglyph3d: ['options.anaglyph', '3D anaglyph', toggle],
  },
  sound: {
    ...Object.fromEntries(
      [['master', 'Master volume'], ['music', 'Music'], ['record', 'Jukebox and note blocks'], ['weather', 'Weather'], ['block', 'Blocks'], ['hostile', 'Hostile mobs'], ['neutral', 'Friendly mobs'], ['player', 'Players'], ['ambient', 'Ambient'], ['voice', 'Voice'], ['ui', 'UI']].map(
        ([id, plain]): [string, [string, string, Control]] => [`soundCategory_${id}`, [`soundCategory.${id}`, plain, part()]],
      ),
    ),
    music: ['soundCategory.music', 'Music', part()],
    sound: ['options.sound', 'Sound', part()],
    musicFrequency: ['options.music_frequency', 'Music frequency', choice(['DEFAULT', 'options.music_frequency.default', 'Default'], ['FREQUENT', 'options.music_frequency.frequent', 'Frequent'], ['CONSTANT', 'options.music_frequency.constant', 'Constant'])],
    musicToast: ['options.musicToast', 'Music toast', choice(['never', 'options.musicToast.never', 'Never'], ['pause', 'options.musicToast.pauseMenu', 'Pause menu'], ['pause_and_toast', 'options.musicToast.pauseMenuAndToast', 'Pause menu and toast'])],
    showNowPlayingToast: ['options.showNowPlayingToast', 'Show music toast', toggle],
    showSubtitles: ['options.showSubtitles', 'Closed captions', toggle],
    directionalAudio: ['options.directionalAudio', 'Directional audio', toggle],
  },
  controls: {
    mouseSensitivity: ['options.sensitivity', 'Sensitivity', { kind: 'range', min: 0, max: 1, step: 0.005, show: percent(200) }],
    mouseWheelSensitivity: ['options.mouseWheelSensitivity', 'Scroll sensitivity', { kind: 'range', min: 0.25, max: 10, step: 0.25, show: String }],
    invertYMouse: ['options.invertMouseY', 'Invert mouse Y', toggle],
    invertXMouse: ['options.invertMouseX', 'Invert mouse X', toggle],
    discrete_mouse_scroll: ['options.discrete_mouse_scroll', 'Discrete scrolling', toggle],
    rawMouseInput: ['options.rawMouseInput', 'Raw input', toggle],
    touchscreen: ['options.touchscreen', 'Touchscreen mode', toggle],
    toggleCrouch: ['key.sneak', 'Toggle sneak', choice(['false', 'options.key.hold', 'Hold'], ['true', 'options.key.toggle', 'Toggle'])],
    toggleSprint: ['key.sprint', 'Toggle sprint', choice(['false', 'options.key.hold', 'Hold'], ['true', 'options.key.toggle', 'Toggle'])],
    toggleAttack: ['key.attack', 'Toggle attack', choice(['false', 'options.key.hold', 'Hold'], ['true', 'options.key.toggle', 'Toggle'])],
    toggleUse: ['key.use', 'Toggle use', choice(['false', 'options.key.hold', 'Hold'], ['true', 'options.key.toggle', 'Toggle'])],
    autoJump: ['options.autoJump', 'Auto-jump', toggle],
    sprintWindow: ['options.sprintWindow', 'Sprint window', whole(0, 10, (value, words) => (value ? String(value) : off(words)))],
    rotateWithMinecart: ['options.rotateWithMinecart', 'Rotate with minecarts', toggle],
    operatorItemsTab: ['options.operatorItemsTab', 'Operator items tab', toggle],
  },
  chat: {
    chatVisibility: ['options.chat.visibility', 'Chat', choice(['0', 'options.chat.visibility.full', 'Shown'], ['1', 'options.chat.visibility.system', 'Commands only'], ['2', 'options.chat.visibility.hidden', 'Hidden'])],
    chatColors: ['options.chat.color', 'Colors', toggle],
    chatLinks: ['options.chat.links', 'Web links', toggle],
    chatLinksPrompt: ['options.chat.links.prompt', 'Prompt on links', toggle],
    chatOpacity: ['options.chat.opacity', 'Chat text opacity', part()],
    textBackgroundOpacity: ['options.accessibility.text_background_opacity', 'Text background opacity', part()],
    chatScale: ['options.chat.scale', 'Chat text size', part()],
    chatLineSpacing: ['options.chat.line_spacing', 'Line spacing', part()],
    chatWidth: ['options.chat.width', 'Width', part()],
    chatHeightFocused: ['options.chat.height.focused', 'Focused height', part()],
    chatHeightUnfocused: ['options.chat.height.unfocused', 'Unfocused height', part()],
    chatDelay: ['options.chat.delay_instant', 'Chat delay', { kind: 'range', min: 0, max: 6, step: 0.1, show: seconds }],
    autoSuggestions: ['options.autoSuggestCommands', 'Command suggestions', toggle],
    hideMatchedNames: ['options.hideMatchedNames', 'Hide matched names', toggle],
    onlyShowSecureChat: ['options.onlyShowSecureChat', 'Only show secure chat', toggle],
    saveChatDrafts: ['options.chat.drafts', 'Save unsent chats', toggle],
  },
  accessibility: {
    lang: ['options.language.title', 'Language', { kind: 'language' }],
    narrator: ['options.narrator', 'Narrator', choice(['0', 'options.narrator.off', 'Off'], ['1', 'options.narrator.all', 'Narrates all'], ['2', 'options.narrator.chat', 'Narrates chat'], ['3', 'options.narrator.system', 'Narrates system'])],
    narratorHotkey: ['options.accessibility.narrator_hotkey', 'Narrator hotkey', toggle],
    highContrast: ['options.accessibility.high_contrast', 'High contrast', toggle],
    highContrastBlockOutline: ['options.accessibility.high_contrast_block_outline', 'High contrast block outlines', toggle],
    menuBackgroundBlurriness: ['options.accessibility.menu_background_blurriness', 'Menu background blur', whole(0, 10, (value, words) => (value ? String(value) : off(words)))],
    backgroundForChatOnly: ['options.accessibility.text_background', 'Text background', choice(['true', 'options.accessibility.text_background.chat', 'Chat'], ['false', 'options.accessibility.text_background.everywhere', 'Everywhere'])],
    screenEffectScale: ['options.screenEffectScale', 'Distortion effects', part()],
    fovEffectScale: ['options.fovEffectScale', 'FOV effects', part()],
    darknessEffectScale: ['options.darknessEffectScale', 'Darkness pulsing', part()],
    damageTiltStrength: ['options.damageTiltStrength', 'Damage tilt', part()],
    glintSpeed: ['options.glintSpeed', 'Glint speed', part()],
    glintStrength: ['options.glintStrength', 'Glint strength', part()],
    hideLightningFlashes: ['options.hideLightningFlashes', 'Hide sky flashes', toggle],
    darkMojangStudiosBackground: ['options.darkMojangStudiosBackgroundColor', 'Monochrome logo', toggle],
    hideSplashTexts: ['options.hideSplashTexts', 'Hide splash texts', toggle],
    panoramaScrollSpeed: ['options.accessibility.panorama_speed', 'Panorama scroll speed', part()],
    notificationDisplayTime: ['options.notifications.display_time', 'Notification time', { kind: 'range', min: 0.5, max: 10, step: 0.1, show: (value) => `${value}x` }],
    forceUnicodeFont: ['options.forceUnicodeFont', 'Force Unicode font', toggle],
    japaneseGlyphVariants: ['options.japaneseGlyphVariants', 'Japanese glyph variants', toggle],
  },
  skin: {
    ...Object.fromEntries(
      [['cape', 'cape', 'Cape'], ['jacket', 'jacket', 'Jacket'], ['left_sleeve', 'left_sleeve', 'Left sleeve'], ['right_sleeve', 'right_sleeve', 'Right sleeve'], ['left_pants_leg', 'left_pants_leg', 'Left pant leg'], ['right_pants_leg', 'right_pants_leg', 'Right pant leg'], ['hat', 'hat', 'Hat']].map(
        ([id, name, plain]): [string, [string, string, Control]] => [`modelPart_${id}`, [`options.modelPart.${name}`, plain, toggle]],
      ),
    ),
    mainHand: ['options.mainHand', 'Main hand', choice(['left', 'options.mainHand.left', 'Left'], ['right', 'options.mainHand.right', 'Right'])],
  },
};

const KNOWN = new Map<string, Known>();
for (const [section, options] of Object.entries(TABLE)) {
  for (const [key, [name, plain, control]] of Object.entries(options)) KNOWN.set(key, { section: section as Section, name, plain, control });
}
/** The order the game's own menus use, which is the order of the table. */
const ORDER = new Map([...KNOWN.keys()].map((key, index) => [key, index]));

/** Named by the game under another key, but not worth a row of their own. */
const MORE_NAMES: Record<string, string> = {
  allowServerListing: 'options.allowServerListing',
  allowCursorChanges: 'options.allowCursorChanges',
  quitShortcuts: 'options.quitShortcuts',
  ctrlClickEmulatesRightClick: 'options.ctrlClickEmulatesRightClick',
  inGameNotification: 'options.inGameNotification',
  macFullscreenMenuVisibility: 'options.macFullscreenMenuVisibility',
  soundDevice: 'options.audioDevice',
  sharePresence: 'options.sharePresence',
};

/** Things the game notes down for itself. Changing them here does nothing useful. */
const NOTES = new Set(['joinedFirstServer', 'startedCleanly', 'onboardAccessibility', 'glDebugVerbosity', 'overrideWidth', 'overrideHeight', 'tutorialStep', 'version', 'resourcePacks', 'incompatibleResourcePacks', 'lastServer', 'skipRealms32bitWarning']);

export interface Row {
  key: string;
  /** As it's stored, without the quotes newer versions put around words. */
  value: string;
  quoted: boolean;
  shared: boolean;
  section: Section;
  label: string;
  control: Control;
  /** The heading a key sits under, for keys. */
  group: string;
}

/** `toggleShaders` and `open_menu` as words. */
function spelledOut(key: string): string {
  const last = key.split(/[.:]/).at(-1) ?? key;
  const words = last.replace(/_/g, ' ').replace(/([a-z\d])([A-Z])/g, '$1 $2').trim().toLowerCase();
  return words ? words[0].toUpperCase() + words.slice(1) : key;
}

const KEY_GROUPS: [string, string, string[]][] = [
  ['movement', 'Movement', ['forward', 'left', 'back', 'right', 'jump', 'sneak', 'sprint']],
  ['gameplay', 'Gameplay', ['attack', 'use', 'pickItem', 'drop']],
  ['inventory', 'Inventory', ['inventory', 'swapOffhand', 'swapHands', 'hotbar.1', 'hotbar.2', 'hotbar.3', 'hotbar.4', 'hotbar.5', 'hotbar.6', 'hotbar.7', 'hotbar.8', 'hotbar.9']],
  ['creative', 'Creative mode', ['loadToolbarActivator', 'saveToolbarActivator']],
  ['multiplayer', 'Multiplayer', ['chat', 'command', 'playerlist', 'socialInteractions', 'friends']],
  ['misc', 'Miscellaneous', ['screenshot', 'togglePerspective', 'smoothCamera', 'fullscreen', 'advancements', 'quickActions', 'toggleGui', 'toggleSpectatorShaderEffects', 'spectatorOutlines', 'spectatorHotbar', 'streamStartStop', 'streamPauseUnpause', 'streamCommercial', 'streamToggleMic']],
];

/** Marks keys a mod added, whose heading is the launcher's own. */
export const FROM_MODS = 'mods';

function keyGroup(id: string, words: Words): string {
  const name = id.replace(/^key\./, '');
  const found = KEY_GROUPS.find(([, , keys]) => keys.includes(name));
  if (found) return words[`key.categories.${found[0]}`] ?? words[`key.category.minecraft.${found[0]}`] ?? found[1];
  if (name.startsWith('debug.')) return words['key.category.minecraft.debug'] ?? 'Debug';
  return FROM_MODS;
}

function groupOrder(id: string): number {
  const name = id.replace(/^key\./, '');
  const at = KEY_GROUPS.findIndex(([, , keys]) => keys.includes(name));
  return at >= 0 ? at : name.startsWith('debug.') ? 90 : 50;
}

export function rowsFor(options: GameOption[], words: Words): Row[] {
  const rows = options
    .filter((option) => !NOTES.has(option.key) && !/resourcepacks$/i.test(option.key))
    .map((option): Row => {
      const quoted = /^".*"$/.test(option.value);
      const value = quoted ? option.value.slice(1, -1) : option.value;
      const base = { key: option.key, value, quoted, shared: option.shared, group: '' };
      if (option.key.startsWith('key_')) {
        const id = option.key.slice(4);
        return { ...base, section: 'controls', label: words[id] ?? spelledOut(id), control: { kind: 'key' }, group: keyGroup(id, words) };
      }
      const known = KNOWN.get(option.key);
      const yesNo = value === 'true' || value === 'false';
      if (!known) return { ...base, section: 'other', label: words[MORE_NAMES[option.key]] ?? spelledOut(option.key), control: yesNo ? toggle : { kind: 'text' } };
      // Some settings were numbers in one version and on or off in another.
      const fits = known.control.kind !== 'choice' || known.control.choices.some((each) => each.value === value);
      const number = known.control.kind !== 'range' || (value !== '' && Number.isFinite(Number(value)));
      const control = fits && number ? known.control : yesNo ? toggle : known.control.kind === 'choice' && value ? { ...known.control, choices: [...known.control.choices, { value, plain: value }] } : known.control.kind === 'range' ? ({ kind: 'text' } as const) : known.control;
      return { ...base, section: known.section, label: words[known.name] ?? known.plain, control };
    });
  const place = (row: Row) => (row.control.kind === 'key' ? 1000 + groupOrder(row.key.slice(4)) : (ORDER.get(row.key) ?? 900));
  return rows.map((row, index) => ({ row, index })).sort((a, b) => place(a.row) - place(b.row) || a.index - b.index).map(({ row }) => row);
}

/** A slider's number the way the game stores it: whole, or always with a point. */
export function stored(control: Control, value: number): string {
  if (control.kind === 'range' && control.whole) return String(Math.round(value));
  const short = String(Number(value.toFixed(4)));
  return short.includes('.') ? short : `${short}.0`;
}

// Keys. Since 1.13 the game names them, like `key.keyboard.left.shift`; before
// that each was a number. Both go by where a key sits on a US keyboard, which is
// also what a browser's `code` says.

/** Browser code, name since 1.13, number before it. */
const KEYS: [string, string, number][] = [
  ['Escape', 'escape', 1], ['Minus', 'minus', 12], ['Equal', 'equal', 13], ['Backspace', 'backspace', 14], ['Tab', 'tab', 15],
  ['BracketLeft', 'left.bracket', 26], ['BracketRight', 'right.bracket', 27], ['Enter', 'enter', 28], ['ControlLeft', 'left.control', 29],
  ['Semicolon', 'semicolon', 39], ['Quote', 'apostrophe', 40], ['Backquote', 'grave.accent', 41], ['ShiftLeft', 'left.shift', 42],
  ['Backslash', 'backslash', 43], ['Comma', 'comma', 51], ['Period', 'period', 52], ['Slash', 'slash', 53], ['ShiftRight', 'right.shift', 54],
  ['NumpadMultiply', 'keypad.multiply', 55], ['AltLeft', 'left.alt', 56], ['Space', 'space', 57], ['CapsLock', 'caps.lock', 58],
  ['NumLock', 'num.lock', 69], ['ScrollLock', 'scroll.lock', 70], ['NumpadSubtract', 'keypad.subtract', 74], ['NumpadAdd', 'keypad.add', 78],
  ['NumpadDecimal', 'keypad.decimal', 83], ['F11', 'f11', 87], ['F12', 'f12', 88], ['F13', 'f13', 100], ['F14', 'f14', 101], ['F15', 'f15', 102],
  ['NumpadEqual', 'keypad.equal', 141], ['NumpadEnter', 'keypad.enter', 156], ['ControlRight', 'right.control', 157], ['NumpadDivide', 'keypad.divide', 181],
  ['PrintScreen', 'print.screen', 183], ['AltRight', 'right.alt', 184], ['Pause', 'pause', 197], ['Home', 'home', 199], ['ArrowUp', 'up', 200],
  ['PageUp', 'page.up', 201], ['ArrowLeft', 'left', 203], ['ArrowRight', 'right', 205], ['End', 'end', 207], ['ArrowDown', 'down', 208],
  ['PageDown', 'page.down', 209], ['Insert', 'insert', 210], ['Delete', 'delete', 211], ['MetaLeft', 'left.win', 219], ['MetaRight', 'right.win', 220],
  ['ContextMenu', 'menu', 221],
  ...[...'1234567890'].map((digit, at): [string, string, number] => [`Digit${digit}`, digit, 2 + at]),
  ...[...'QWERTYUIOP'].map((letter, at): [string, string, number] => [`Key${letter}`, letter.toLowerCase(), 16 + at]),
  ...[...'ASDFGHJKL'].map((letter, at): [string, string, number] => [`Key${letter}`, letter.toLowerCase(), 30 + at]),
  ...[...'ZXCVBNM'].map((letter, at): [string, string, number] => [`Key${letter}`, letter.toLowerCase(), 44 + at]),
  ...Array.from({ length: 10 }, (_, at): [string, string, number] => [`F${at + 1}`, `f${at + 1}`, 59 + at]),
  ...[[7, 71], [8, 72], [9, 73], [4, 75], [5, 76], [6, 77], [1, 79], [2, 80], [3, 81], [0, 82]].map(([digit, code]): [string, string, number] => [`Numpad${digit}`, `keypad.${digit}`, code]),
];
const BY_CODE = new Map(KEYS.map((key) => [key[0], key]));
const BY_NUMBER = new Map(KEYS.map((key) => [key[2], key]));

export const unbound = (legacy: boolean) => (legacy ? '0' : 'key.keyboard.unknown');

export function pressed(event: KeyboardEvent, legacy: boolean): string | null {
  const key = BY_CODE.get(event.code);
  return key ? (legacy ? String(key[2]) : `key.keyboard.${key[1]}`) : null;
}

/** A browser counts the wheel as 1 and the right button as 2. The game's old numbers swap them. */
export function clicked(button: number, legacy: boolean): string {
  if (legacy) return String(-100 + ([0, 2, 1][button] ?? button));
  return `key.mouse.${['left', 'middle', 'right'][button] ?? button + 1}`;
}

const MOUSE: Record<string, string> = { left: 'Left button', right: 'Right button', middle: 'Middle button' };

/** What a stored key says on the keyboard. Empty when nothing is bound. */
export function keyLabel(value: string, words: Words): string {
  let name = value;
  let modifier = '';
  if (/^-?\d+/.test(value)) {
    const number = Number.parseInt(value, 10);
    modifier = value.split(':')[1] ?? '';
    if (number === 0) return '';
    if (number < 0) name = `key.mouse.${{ 0: 'left', 1: 'right', 2: 'middle' }[number + 100] ?? number + 101}`;
    else {
      const key = BY_NUMBER.get(number);
      if (!key) return `#${number}`;
      name = `key.keyboard.${key[1]}`;
    }
  } else if (value.includes(':')) {
    // Forge and NeoForge add a held key after the name, like `:CONTROL`.
    [name, modifier] = value.split(':');
  }
  if (name === 'key.keyboard.unknown') return '';
  let label = words[name];
  if (!label && name.startsWith('key.mouse.')) {
    const button = name.slice('key.mouse.'.length);
    label = MOUSE[button] ?? fill(words['key.mouse'], 'Button %s', button);
  }
  if (!label) {
    const short = name.replace('key.keyboard.', '');
    label = short.length === 1 ? short.toUpperCase() : /^f\d+$/.test(short) ? short.toUpperCase() : short.split('.').map((each) => each[0].toUpperCase() + each.slice(1)).join(' ');
  }
  const held = modifier && modifier !== 'NONE' ? `${modifier[0]}${modifier.slice(1).toLowerCase()} + ` : '';
  return held + label;
}

/**
 * Which other settings use the same key. The debug keys only count against each
 * other, because the game reads them while F3 is held.
 */
export function clashes(rows: Row[]): Map<string, string[]> {
  const users = new Map<string, Row[]>();
  for (const row of rows) {
    if (row.control.kind !== 'key' || row.key === 'key_key.debug.modifier' || !keyLabel(row.value, {})) continue;
    const debug = row.key.startsWith('key_key.debug.') && row.key !== 'key_key.debug.overlay';
    const slot = `${debug ? 'debug ' : ''}${row.value}`;
    users.set(slot, [...(users.get(slot) ?? []), row]);
  }
  const found = new Map<string, string[]>();
  for (const same of users.values()) {
    if (same.length < 2) continue;
    for (const row of same) found.set(row.key, same.filter((other) => other !== row).map((other) => other.label));
  }
  return found;
}

/** The game's language for the launcher's, to ask for names in. */
export const GAME_LANGUAGE: Record<string, string> = { en: 'en_us', es: 'es_es', pt: 'pt_br', fr: 'fr_fr', de: 'de_de', ru: 'ru_ru', zh: 'zh_cn' };

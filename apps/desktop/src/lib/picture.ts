import { app } from './state.svelte';

/** Puts a picture on the clipboard. It takes a promise so the click that asked for it still counts. */
export async function copyPicture(png: Promise<Blob>) {
  try {
    await navigator.clipboard.write([new ClipboardItem({ 'image/png': png })]);
    app.toast('good', 'Picture copied');
  } catch (error) {
    app.fail(error, 'Could not copy that picture');
  }
}

/** The picture at an address this page may read, as a PNG. */
export async function loadPicture(source: string): Promise<Blob> {
  const image = new Image();
  image.crossOrigin = 'anonymous';
  image.src = source;
  await image.decode();
  const canvas = document.createElement('canvas');
  canvas.width = image.naturalWidth;
  canvas.height = image.naturalHeight;
  canvas.getContext('2d')!.drawImage(image, 0, 0);
  return new Promise((resolve, reject) => canvas.toBlob((blob) => (blob ? resolve(blob) : reject(new Error('The picture could not be read.'))), 'image/png'));
}

/** Base64 without the part that says what it is, the way the core takes pictures. */
export async function base64(blob: Blob): Promise<string> {
  const reader = new FileReader();
  await new Promise((resolve, reject) => {
    reader.onload = resolve;
    reader.onerror = () => reject(reader.error);
    reader.readAsDataURL(blob);
  });
  return String(reader.result).split(',')[1];
}

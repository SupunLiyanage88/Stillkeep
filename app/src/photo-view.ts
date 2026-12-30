// Offsets are measured from the viewport center, in screen axes even after rotation.
export class PhotoView {
  private width: number;
  private height: number;
  private viewportWidth = 0;
  private viewportHeight = 0;
  x = 0;
  y = 0;
  angle = 0;
  scale = 1;
  fitting = true;

  constructor(width: number, height: number) {
    this.width = width;
    this.height = height;
  }

  get fitScale() {
    return Math.min(this.viewportWidth / this.width, this.viewportHeight / this.height, this.maxScale);
  }
  get minScale() { return Math.min(0.05, this.fitScale); }
  get maxScale() { return 16; }
  get limitX() { return Math.max(0, (this.width * this.scale - this.viewportWidth) / 2); }
  get limitY() { return Math.max(0, (this.height * this.scale - this.viewportHeight) / 2); }

  resize(width: number, height: number) {
    if (!width || !height) return;
    this.viewportWidth = width;
    this.viewportHeight = height;
    if (this.fitting) this.fit();
    else this.zoom(this.scale);
  }

  fit() {
    this.scale = this.fitScale;
    this.x = this.y = 0;
    this.fitting = true;
  }

  pan(x: number, y: number) {
    this.x = Math.max(-this.limitX, Math.min(this.limitX, x));
    this.y = Math.max(-this.limitY, Math.min(this.limitY, y));
  }

  zoom(scale: number, anchorX = 0, anchorY = 0) {
    const next = Math.max(this.minScale, Math.min(this.maxScale, scale));
    const ratio = next / this.scale;
    this.scale = next;
    this.fitting = false;
    // Keep the same image point under the cursor until an edge hits the viewport.
    this.pan(anchorX + (this.x - anchorX) * ratio, anchorY + (this.y - anchorY) * ratio);
  }

  rotate(direction: 1 | -1) {
    this.angle += direction * 90;
    [this.width, this.height] = [this.height, this.width];
    if (this.fitting) this.fit();
    else this.pan(-direction * this.y, direction * this.x);
  }
}

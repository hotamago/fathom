import type Cairo from 'cairo';
import GObject from 'gi://GObject';
import St from 'gi://St';

import {guard} from '../core/guard.ts';
import {curves, topOf, type Series} from '../lib/graph.ts';

/** Lines over time. The color is the text color that the theme gives this widget. */
export class Graph extends St.DrawingArea {
    static {
        GObject.registerClass({GTypeName: 'FathomGraph'}, this);
    }

    private series: Series[] = [];
    private fixedTop = NaN;
    private floor = 1;
    top = 1;

    static create(styleClass: string, series: Series[], fixedTop: number, floor: number): Graph {
        const graph = new Graph({style_class: `fathom-graph ${styleClass}`, x_expand: true});
        graph.series = series;
        graph.fixedTop = fixedTop;
        graph.floor = floor;
        graph.refresh();
        return graph;
    }

    replace(series: Series[]): void {
        this.series = series;
        this.refresh();
    }

    refresh(): void {
        this.top = topOf(this.series.map(s => s.values), this.fixedTop, this.floor);
        this.queue_repaint();
    }

    override vfunc_repaint(): void {
        const cr = this.get_context();
        guard('graph', () => this.draw(cr))();
        // Without this the surface stays until the garbage collector runs.
        (cr as unknown as {$dispose(): void}).$dispose();
    }

    private draw(cr: Cairo.Context): void {
        const [width, height] = this.get_surface_size();
        const {scaleFactor} = St.ThemeContext.get_for_stage(global.stage);
        const color = this.get_theme_node().get_foreground_color();
        const line = 1.5 * scaleFactor;
        const paint = (alpha: number) =>
            cr.setSourceRGBA(color.red / 255, color.green / 255, color.blue / 255, color.alpha / 255 * alpha);
        const x = (u: number) => line / 2 + u * (width - line);
        const y = (v: number) => line / 2 + v * (height - line);
        cr.setLineWidth(line);
        cr.setLineJoin(1);
        cr.setLineCap(1);
        this.series.forEach(({values}, i) => {
            for (const run of curves(values, this.top)) {
                run.forEach(([u, v], n) => n ? cr.lineTo(x(u), y(v)) : cr.moveTo(x(u), y(v)));
                paint(i ? 0.45 : 1);
                if (i) {
                    cr.stroke();
                    continue;
                }
                cr.strokePreserve();
                cr.lineTo(x(run[run.length - 1][0]), height);
                cr.lineTo(x(run[0][0]), height);
                cr.closePath();
                paint(0.18);
                cr.fill();
            }
        });
    }
}

/** One upright bar for each core. */
export class Bars extends St.DrawingArea {
    static {
        GObject.registerClass({GTypeName: 'FathomBars'}, this);
    }

    private values: number[] = [];

    static create(): Bars {
        return new Bars({style_class: 'fathom-graph fathom-bars', x_expand: true});
    }

    setValues(values: number[]): void {
        this.values = values;
        this.queue_repaint();
    }

    override vfunc_repaint(): void {
        const cr = this.get_context();
        guard('bars', () => this.draw(cr))();
        (cr as unknown as {$dispose(): void}).$dispose();
    }

    private draw(cr: Cairo.Context): void {
        const [width, height] = this.get_surface_size();
        const color = this.get_theme_node().get_foreground_color();
        const step = width / Math.max(1, this.values.length);
        const gap = Math.min(step * 0.3, 4);
        this.values.forEach((value, i) => {
            const left = i * step + gap / 2;
            const fill = (alpha: number, share: number) => {
                cr.setSourceRGBA(color.red / 255, color.green / 255, color.blue / 255, color.alpha / 255 * alpha);
                cr.rectangle(left, height * (1 - share), step - gap, height * share);
                cr.fill();
            };
            fill(0.15, 1);
            fill(1, Math.min(1, Math.max(0, value / 100 || 0)));
        });
    }
}

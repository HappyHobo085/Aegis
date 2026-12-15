import { reactCompilerPreset, default as react } from '@vitejs/plugin-react';
import babel from '@rolldown/plugin-babel';
import type { PluginOption } from 'vite';

export function reactPlugins(): PluginOption[] {
  return [react(), babel({ presets: [reactCompilerPreset()] })];
}

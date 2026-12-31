# wgpu-hal, with three fixes

A copy of [wgpu-hal](https://github.com/gfx-rs/wgpu) 30.0.1, by the gfx-rs
developers (MIT or Apache-2.0, see the two licence files), without its
examples. What changes from the original is in `src/gles/`, marked with
"Cuarentena" (it also counts how often the driver's context is taken and how
long that takes, for the session's log):

- On an OpenGL 4.0 or 4.1 whose driver has compute shaders as an extension,
  the shaders were written without the places of their textures and uniforms,
  and nobody gave them any either: all of them read the first texture. The
  world was full of holes and nobody was seen in it.
- On a desktop OpenGL, float textures can be drawn on without an extension.
- On an OpenGL before 4.4, what is written goes from the processor's memory
  and not through mapped buffers, also when the driver has `buffer_storage` as
  an extension: each write took the driver's context four or five times, 74 a
  frame, and that was 4 or 5 ms of each on an Intel HD Graphics 2500.

`pz-gpu`'s tests cover it when they run on that OpenGL (`docs/CUARENTENA.md`,
"El camino de OpenGL"). Remove this copy once wgpu has them.

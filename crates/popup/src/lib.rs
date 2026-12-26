//! The switch popup of Keywave without a window or a graphics card: it works out
//! what every frame shows, and has the shaders that draw it.
//!
//! The app draws the frames with wgpu. Anything that runs WGSL, or what Naga makes
//! of it, can do the same, so the website draws them with WebGL.
//!
//! [`show::Show`] takes each [`switch::Switch`] and gives a [`show::Frame`] for a
//! moment. Draw its light with [`light::SHADERS`], the logos of the computers, and
//! its names with [`name::SHADER`].
pub mod fit;
pub mod flight;
pub mod letters;
pub mod light;
pub mod logos;
pub mod name;
pub mod show;
pub mod strands;
pub mod switch;

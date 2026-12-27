use studio_render::{BlendMode, Camera, Frame, Mat4, MeshData, MeshInstance, Renderer};

#[test]
fn transparent_background_and_partial_alpha_survive_readback() {
    let mut renderer = Renderer::with_size(64, 64).unwrap();
    let mut frame = Frame::new(Camera::look_at([0., 0., 3.], [0., 0., 0.], 45.));
    let mesh = renderer
        .create_mesh(&MeshData {
            positions: vec![[-1., -1., 0.], [1., -1., 0.], [0., 1., 0.]],
            indices: vec![0, 1, 2],
            ..Default::default()
        })
        .unwrap();
    let mut instance = MeshInstance::new(mesh, Mat4::IDENTITY);
    instance.blend = BlendMode::Alpha;
    instance.color = [1., 0., 0., 0.5];
    instance.emissive = 1.;
    frame.meshes.push(instance);
    let image = renderer.render_transparent(&frame).unwrap();
    assert_eq!(image.data[3], 0);
    let center = (32 * 64 + 32) * 4;
    assert!(image.data[center] > 250);
    assert!((126..=129).contains(&image.data[center + 3]));
    assert_eq!(renderer.render(&frame).unwrap().data[3], 255);
}

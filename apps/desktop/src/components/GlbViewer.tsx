import { useEffect, useRef, useState } from "react";
import * as THREE from "three";
import { GLTFLoader } from "three/examples/jsm/loaders/GLTFLoader.js";
import { OrbitControls } from "three/examples/jsm/controls/OrbitControls.js";

interface Props {
  glbBase64: string;
  label?: string;
}

export function GlbViewer({ glbBase64, label }: Props) {
  const hostRef = useRef<HTMLDivElement | null>(null);
  const [err, setErr] = useState<string | null>(null);

  useEffect(() => {
    const el = hostRef.current;
    if (!el || !glbBase64) return;

    setErr(null);
    const width = el.clientWidth || 640;
    const height = el.clientHeight || 300;

    const scene = new THREE.Scene();
    scene.background = new THREE.Color("#0B0C15");

    const camera = new THREE.PerspectiveCamera(42, width / height, 0.1, 10000);
    camera.position.set(120, 90, 140);

    const renderer = new THREE.WebGLRenderer({ antialias: true });
    renderer.setSize(width, height);
    renderer.setPixelRatio(Math.min(window.devicePixelRatio || 1, 2));
    el.innerHTML = "";
    el.appendChild(renderer.domElement);

    const controls = new OrbitControls(camera, renderer.domElement);
    controls.enableDamping = true;

    scene.add(new THREE.AmbientLight(0xffffff, 0.75));
    const dir1 = new THREE.DirectionalLight(0xfff4ee, 1.1);
    dir1.position.set(120, 200, 160);
    scene.add(dir1);
    const dir2 = new THREE.DirectionalLight(0xc57b71, 0.45);
    dir2.position.set(-140, -60, -120);
    scene.add(dir2);

    const binary = atob(glbBase64);
    const bytes = new Uint8Array(binary.length);
    for (let i = 0; i < binary.length; i++) {
      bytes[i] = binary.charCodeAt(i);
    }

    const loader = new GLTFLoader();
    loader.parse(
      bytes.buffer,
      "",
      (gltf) => {
        const root = gltf.scene;
        scene.add(root);
        const box = new THREE.Box3().setFromObject(root);
        const center = box.getCenter(new THREE.Vector3());
        const size = box.getSize(new THREE.Vector3());
        const maxDim = Math.max(size.x, size.y, size.z, 1);
        root.position.sub(center);
        camera.position.set(maxDim * 1.15, maxDim * 0.85, maxDim * 1.35);
        camera.lookAt(0, 0, 0);
        controls.update();
      },
      (e) => {
        setErr(String(e));
      }
    );

    let raf = 0;
    const tick = () => {
      raf = requestAnimationFrame(tick);
      controls.update();
      renderer.render(scene, camera);
    };
    tick();

    const onResize = () => {
      if (!el) return;
      const w = el.clientWidth || 640;
      const h = el.clientHeight || 300;
      camera.aspect = w / h;
      camera.updateProjectionMatrix();
      renderer.setSize(w, h);
    };
    window.addEventListener("resize", onResize);

    return () => {
      cancelAnimationFrame(raf);
      window.removeEventListener("resize", onResize);
      controls.dispose();
      renderer.dispose();
    };
  }, [glbBase64]);

  return (
    <div style={{ position: "relative", width: "100%", height: 300, border: "1px solid var(--line)" }}>
      <div ref={hostRef} style={{ width: "100%", height: "100%" }} />
      {label && (
        <div
          className="mono"
          style={{
            position: "absolute",
            left: 10,
            bottom: 8,
            fontSize: 10,
            color: "#A6929A",
            pointerEvents: "none",
          }}
        >
          {label} · drag to orbit · scroll to zoom
        </div>
      )}
      {err && (
        <div
          className="mono"
          style={{
            position: "absolute",
            inset: 0,
            display: "flex",
            alignItems: "center",
            justifyContent: "center",
            color: "#E87A7A",
            fontSize: 12,
            padding: 16,
          }}
        >
          {err}
        </div>
      )}
    </div>
  );
}

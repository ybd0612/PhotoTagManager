import React from 'react';
import ReactDOM from 'react-dom/client';
import App from './App';
// 第三方视觉库：进场动画、加载指示器、空状态纹理、图标字体。
// 统一在这里引入，配合 html[data-reduce-motion] 做低性能设备的动画降级。
import 'animate.css/animate.min.css';
import 'spinkit/spinkit.min.css';
import 'pattern.css/dist/pattern.min.css';
import 'remixicon/fonts/remixicon.css';
import './styles/index.css';

ReactDOM.createRoot(document.getElementById('root') as HTMLElement).render(
  <React.StrictMode>
    <App />
  </React.StrictMode>
);

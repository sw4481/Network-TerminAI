import React from 'react';
import { createRoot } from 'react-dom/client';
import { CoursesWorkspace } from '../../src/features/courses/CoursesWorkspace';
import '../../src/theme/themes.css';
createRoot(document.getElementById('root')!).render(<CoursesWorkspace onClose={() => { location.href = '/'; }} />);

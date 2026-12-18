#ifndef ARDIA_WIN_RENDERER_WIN_PAGE_AGENT_H_
#define ARDIA_WIN_RENDERER_WIN_PAGE_AGENT_H_

namespace content {
class RenderFrame;
}

namespace ardia_win {

void CreateWinPageAgent(content::RenderFrame* frame);
void RunWinPageAgentAtDocumentStart(content::RenderFrame* frame);

}

#endif

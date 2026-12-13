var SharePage = function() {};

SharePage.prototype = {
  run: function(parameters) {
    parameters.completionFunction({ url: document.URL, title: document.title });
  },
  finalize: function(parameters) {}
};

var ExtensionPreprocessingJS = new SharePage();

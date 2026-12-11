from flask import render_template_string

def test_plain_template(app, client):
    @app.get("/")
    def page():
        return render_template_string("Hello")

    response = client.get("/")
    assert response.data == b"Hello"
    assert "Cookie" not in response.vary

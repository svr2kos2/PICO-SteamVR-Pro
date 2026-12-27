using System;
using System.Collections.Generic;
using static System.Math;

namespace Psvrp
{
    // Coordinates in the chart are tangent-plane units, q = tan(theta) * 180/pi.
    public class LayerChart
    {
        public string Path, Reason;
        public bool Valid;
        public int Width, Height;
        public int? ModeId;
        public double CenterX, CenterY, ScaleX, ScaleY, Nyquist;
        public Marker[] Markers = new Marker[4];
        public Band[] Bands = Array.Empty<Band>();
        public Band[] Left, Right;

        public class Marker
        {
            public string Color;
            public double X, Y;
            public int Area;
        }

        public class Band
        {
            public double Frequency, Nyquist = double.PositiveInfinity;
            public int Samples;
            public bool Resolvable;
            public double Mean, Contrast, RmsContrast, R2;
            public double PeakFrequency, PeakContrast;
            public double? PhaseDeg;
            double c, s, cc, ss, cs, y, yy, cy, sy;
            readonly List<(double qx, double value)> strip = new();

            internal void Add(double qx, double dy, double value, double nyquist)
            {
                if (Abs(dy)<.09) strip.Add((qx,value));
                double u = Cos(2 * PI * Frequency * qx), v = Sin(2 * PI * Frequency * qx);
                Nyquist = Min(Nyquist, nyquist);
                Samples++;
                c += u; s += v; cc += u*u; ss += v*v; cs += u*v;
                y += value; yy += value*value; cy += u*value; sy += v*value;
            }

            // Regress y on 1, cos(wq), sin(wq) using centered sums of products.
            // RMS also captures aliases or phase drift that the coherent fit rejects.
            internal void Fit(double center=0, double span=6.4)
            {
                if (Samples == 0) Nyquist = 0;
                if (Samples < 32) return;
                cc -= c*c/Samples; ss -= s*s/Samples; cs -= c*s/Samples;
                cy -= c*y/Samples; sy -= s*y/Samples; yy -= y*y/Samples;
                Mean = y/Samples;
                if (Mean <= 0) return;
                // Look for aliases at other frequencies, independently of
                // the fit at the requested frequency. Use a narrow central
                // strip with a Hann window to avoid the edges of the band.
                for (int k=8; k<Min(Nyquist,26)*32; ++k)
                {
                    double f=k/32.0, u=0, v=0, sum=0;
                    foreach (var (qx,value) in strip)
                    {
                        double weight=1+Cos(PI*(qx-center)/span), phase=2*PI*f*qx;
                        u+=weight*(value-Mean)*Cos(phase);
                        v+=weight*(value-Mean)*Sin(phase);
                        sum+=weight;
                    }
                    if (sum<=0) continue;
                    double amplitude=2*Sqrt(u*u+v*v)/(sum*Mean);
                    if (amplitude>PeakContrast) { PeakContrast=amplitude; PeakFrequency=f; }
                }
                RmsContrast = Sqrt(2*Max(0, yy)/Samples)/Mean;
                double det = cc*ss - cs*cs;
                if (det < .001*Samples*Samples) return;
                Resolvable = Frequency < Nyquist;
                double a = (cy*ss - sy*cs)/det, b = (sy*cc - cy*cs)/det;
                Mean = (y - a*c - b*s)/Samples;
                if (Mean <= 0 || yy < 1e-8) return;
                Contrast = Sqrt(a*a+b*b)/Mean;
                R2 = Min(1, Max(0, (a*cy+b*sy)/yy));
                if (Contrast > 1e-5) PhaseDeg = Atan2(-b,a)*180/PI;
            }
        }

        public static LayerChart Failure(string path, string reason) =>
            new LayerChart { Path = path, Reason = reason };

        LayerChart Invalid(string reason)
        {
            Reason = reason;
            return this;
        }

        static readonly string[] names = {"Red", "Green", "Blue", "Yellow"};
        static readonly int[] frequencies = {3,6,9,12,14,17,20};

        // Chroma-weighted centroids reduce the effect of filtered edges. Ignore
        // gray content and retain the largest compact patch of each color.
        void Locate(int stride, byte[] pixels)
        {
            var map = new byte[Width*Height];
            var weights = new byte[map.Length];
            for (int y=0; y<Height; ++y)
            for (int x=0; x<Width; ++x)
            {
                int i = y*stride + 3*x, n = y*Width + x;
                int b = pixels[i], g = pixels[i+1], r = pixels[i+2];
                int gap = Max(r, Max(g,b)) - Min(r, Min(g,b));
                if (gap < 36) continue;
                if (Min(r,g)-b > gap*.68) map[n] = 4;
                else if (r-Max(g,b) > gap*.68) map[n] = 1;
                else if (g-Max(r,b) > gap*.68) map[n] = 2;
                else if (b-Max(r,g) > gap*.68) map[n] = 3;
                weights[n] = (byte)gap;
            }
            var queue = new Queue<int>();
            for (int start=0; start<map.Length; ++start)
            {
                byte label = map[start];
                if (label == 0) continue;
                void Visit(int n)
                {
                    if (map[n] != label) return;
                    map[n] = 0;
                    queue.Enqueue(n);
                }
                Visit(start);
                int left=Width, right=0, top=Height, bottom=0, count=0;
                double sum=0, sx=0, sy=0;
                while (queue.Count > 0)
                {
                    int n = queue.Dequeue(), x = n % Width, y = n / Width;
                    ++count;
                    sum += weights[n]; sx += x*weights[n]; sy += y*weights[n];
                    left = Min(left,x); top = Min(top,y);
                    right = Max(right,x); bottom = Max(bottom,y);
                    if (x>0) Visit(n-1);
                    if (x+1<Width) Visit(n+1);
                    if (y>0) Visit(n-Width);
                    if (y+1<Height) Visit(n+Width);
                }
                int w = right-left+1, h = bottom-top+1;
                if (w<3 || h<3 || w>2*h || h>2*w || count < .4*w*h) continue;
                if (count > (Markers[label-1]?.Area ?? 0))
                    Markers[label-1] = new Marker {Color=names[label-1], Area=count, X=sx/sum+.5, Y=sy/sum+.5};
            }
        }

        public static LayerChart Measure(string path, int width, int height, int stride, byte[] pixels)
        {
            var chart = new LayerChart {Path=path, Width=width, Height=height};
            chart.Locate(stride, pixels);
            return chart.Analyze(stride, pixels);
        }

        LayerChart Analyze(int stride, byte[] pixels)
        {
            for (int i=0; i<4; ++i)
                if (Markers[i] == null) return Invalid("Missing marker: " + names[i]);

            // Homography from the unit square (u,v) to PNG pixel centers.
            var tl = Markers[0]; var tr = Markers[1]; var bl = Markers[2]; var br = Markers[3];
            double dx1=tr.X-br.X, dx2=bl.X-br.X, dx3=tl.X-tr.X-bl.X+br.X;
            double dy1=tr.Y-br.Y, dy2=bl.Y-br.Y, dy3=tl.Y-tr.Y-bl.Y+br.Y;
            double det=dx1*dy2-dx2*dy1;
            if (det>=0 || tr.X<=tl.X || br.X<=bl.X || bl.Y<=tl.Y || br.Y<=tr.Y)
                return Invalid("Unexpected marker layout");
            double g=(dx3*dy2-dx2*dy3)/det, h=(dx1*dy3-dx3*dy1)/det;
            if (Abs(g)+Abs(h)>.35) return Invalid("Excessive perspective or mismatched markers");
            double a=tr.X*(1+g)-tl.X, b=bl.X*(1+h)-tl.X;
            double d=tr.Y*(1+g)-tl.Y, e=bl.Y*(1+h)-tl.Y;
            double z=1+.5*(g+h);
            CenterX=(tl.X+.5*(a+b))/z; CenterY=(tl.Y+.5*(d+e))/z;
            double xx=a-g*CenterX, xy=b-h*CenterX, yx=d-g*CenterY, yy=e-h*CenterY;
            ScaleX=Sqrt(xx*xx+yx*yx)/(16*z); ScaleY=Sqrt(xy*xy+yy*yy)/(16*z);
            if (ScaleX<3 || ScaleY<3 || ScaleX>2*ScaleY || ScaleY>2*ScaleX ||
                xx*yy-xy*yx < .75*ScaleX*ScaleY*256*z*z)
                return Invalid("Invalid chart scale or skew");
            double area=1.44*ScaleX*ScaleY;
            foreach (var m in Markers)
                if (m.Area<.35*area || m.Area>2*area) return Invalid("Unexpected marker size: " + m.Color);

            // The tick count above the chart identifies a mode even if the
            // capture was taken one frame too early. Ignore ambiguous patterns.
            double TickSample(double qx)
            {
                double u=(qx+8)/16, v=-2.0/16, w=1+g*u+h*v;
                int x=(int)Floor((a*u+b*v+tl.X)/w), y=(int)Floor((d*u+e*v+tl.Y)/w);
                if (x<0 || y<0 || x>=Width || y>=Height) return double.NaN;
                int i=stride*y+x*3;
                return (pixels[i]+pixels[i+1]+pixels[i+2])/3.0;
            }
            ModeId = ReadMode(TickSample);
            if (ModeId>=12) return Invalid("Motion test uses three moving rows. Inspect direction in the headset.");

            Bands = Array.ConvertAll(frequencies, f => new Band {Frequency=f});
            if (ModeId>=9)
            {
                Left = Array.ConvertAll(frequencies, f => new Band {Frequency=f});
                Right = Array.ConvertAll(frequencies, f => new Band {Frequency=f});
            }
            for (int row=(int)Min(tl.Y,tr.Y); row<=Max(bl.Y,br.Y); ++row)
            for (int col=(int)Min(tl.X,bl.X); col<=Max(tr.X,br.X); ++col)
            {
                // Inverse-project native samples. A rectified image would add
                // an interpolation pass and attenuate the highest frequencies.
                double x=col+.5, y=row+.5;
                double p=a-g*x, r=b-h*x, s=d-g*y, t=e-h*y;
                double j=p*t-r*s;
                if (j<=0) continue;
                double u=((x-tl.X)*t-(y-tl.Y)*r)/j, v=(p*(y-tl.Y)-s*(x-tl.X))/j;
                double qx=16*u-8, qy=16*v-8;
                int band=(int)Floor((qy+5.6)/1.6);
                if (Abs(qx)>6.4 || band<0 || band>=7 || Abs(qy-(band-3)*1.6)>.5) continue;
                int i=row*stride+col*3;
                double value=(.2126*pixels[i+2]+.7152*pixels[i+1]+.0722*pixels[i])/255;
                // Both pixel axes must sample the local grating below 0.5 cyc/px.
                double limit=.5*j/(16*(1+g*u+h*v)*Max(Abs(t),Abs(r)));
                double dy=qy-(band-3)*1.6;
                Bands[band].Add(qx,dy,value,limit);
                if (Left!=null && Abs(qx)>=.4)
                    (qx<0 ? Left : Right)[band].Add(qx,dy,value,limit);
            }
            Nyquist=double.PositiveInfinity;
            foreach (var band in Bands)
            {
                band.Fit();
                Nyquist=Min(Nyquist,band.Nyquist);
            }
            if (Left!=null)
            {
                foreach (var band in Left) band.Fit(-3.4,3);
                foreach (var band in Right) band.Fit(3.4,3);
            }
            if (!Bands[0].Resolvable || Bands[0].Contrast<.05 || Bands[0].R2<.2)
                return Invalid("Low-frequency reference missing or unresolved");
            Valid=true;
            return this;
        }

        static int? ReadMode(Func<double,double> sample)
        {
            double threshold=.4*(sample(-7)+sample(7));
            int count=0;
            double start=0, first=0, last=0;
            bool dark=false;
            for (int i=-232; i<=232; ++i)
            {
                double qx=i/32.0, brightness=sample(qx);
                if (double.IsNaN(brightness)) return null;
                if (brightness<threshold)
                {
                    if (!dark) start=qx;
                    dark=true;
                }
                else if (dark)
                {
                    double center=(start+qx)/2;
                    if (Abs(qx-start-.5)>.25) return null;
                    if (count==0) first=center;
                    else if (Abs(center-last-1)>.25) return null;
                    last=center;
                    ++count;
                    dark=false;
                }
            }
            if (count==0 || dark || Abs(first+last)>.5) return null;
            return count-1;
        }
    }
}
